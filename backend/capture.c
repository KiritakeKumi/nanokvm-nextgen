// SPDX-License-Identifier: AGPL-3.0-only
// One process per shared stream. Close all V4L2 queues on exit, including
// failed probes and HDMI disconnects. stdout carries complete access units.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/videodev2.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <time.h>
#include <sys/stat.h>
#include <pthread.h>
#include <semaphore.h>
#include <unistd.h>

enum { W = 1920, H = 1080, MAX_BUFS = 8 };
static volatile sig_atomic_t force_idr;
static void request_idr(int sig) { (void)sig; force_idr = 1; }

static void check(int ok, const char *why) {
    if (!ok) {
        fprintf(stderr, "sg2002: %s\n", why);
        exit(1);
    }
}

static int call(int fd, unsigned long op, void *arg) {
    int r;
    do r = ioctl(fd, op, arg); while (r < 0 && errno == EINTR);
    return r;
}
#define IO(fd, op, arg) do { if (call(fd, op, arg) < 0) { perror(#op); exit(1); } } while (0)

static int hevc;
static int camera_fd = -1;
static int find_device(int encoder) {
    const char *card = encoder ? (hevc ? "wave4-enc" : "CODA980") : "SG2002 CSI capture";
    unsigned code = encoder ? (hevc ? V4L2_PIX_FMT_HEVC : V4L2_PIX_FMT_H264) : V4L2_PIX_FMT_UYVY;
    for (int n = 0; n < 64; n++) {
        char path[32];
        snprintf(path, sizeof(path), "/dev/video%d", n);
        int fd = open(path, O_RDWR | O_NONBLOCK | O_CLOEXEC);
        if (fd < 0) continue;
        struct v4l2_capability cap = {0};
        struct v4l2_fmtdesc fmt = {.type = encoder && hevc ? V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE : V4L2_BUF_TYPE_VIDEO_CAPTURE};
        if (!call(fd, VIDIOC_QUERYCAP, &cap) &&
            !strcmp((char *)cap.card, card)) {
            // CODA980 decoder and encoder have the same card name.
            while (!call(fd, VIDIOC_ENUM_FMT, &fmt)) {
                if (fmt.pixelformat == code) {
                    fprintf(stderr, "%s: %s\n", path, cap.card);
                    return fd;
                }
                fmt.index++;
            }
        }
        close(fd);
    }
    check(0, encoder ? "encoder unavailable" : "CSI capture unavailable");
    return -1;
}

struct queue {
    int fd;
    enum v4l2_buf_type type;
    unsigned count, bytes;
    unsigned char *buf[MAX_BUFS];
};

static struct queue format(int fd, enum v4l2_buf_type type, unsigned code, unsigned stride) {
    struct v4l2_format f = {.type = type};
    if (V4L2_TYPE_IS_MULTIPLANAR(type)) {
        struct v4l2_pix_format_mplane *mp = &f.fmt.pix_mp;
        mp->width = W;
        mp->height = H;
        mp->field = V4L2_FIELD_NONE;
        mp->pixelformat = code;
        mp->num_planes = 1;
        IO(fd, VIDIOC_S_FMT, &f);
        check(mp->width == W && (mp->height == H || mp->height == 1088) &&
              mp->pixelformat == code && mp->num_planes == 1 &&
              mp->plane_fmt[0].bytesperline == stride && mp->plane_fmt[0].sizeimage,
              "unexpected Wave4 format");
        return (struct queue){.fd=fd, .type=type, .bytes=mp->plane_fmt[0].sizeimage};
    }
    struct v4l2_pix_format *p = &f.fmt.pix;
    p->width = W;
    p->height = H;
    p->pixelformat = code;
    p->field = V4L2_FIELD_NONE;
    IO(fd, VIDIOC_S_FMT, &f);
    check(p->width == W && p->height == H && p->pixelformat == code &&
          p->bytesperline == stride && p->sizeimage > 0, "unexpected V4L2 geometry");
    return (struct queue){.fd = fd, .type = type, .bytes = p->sizeimage};
}

static void plane_for(struct v4l2_buffer *b, struct v4l2_plane *plane) {
    if (V4L2_TYPE_IS_MULTIPLANAR(b->type)) {
        b->length = 1;
        b->m.planes = plane;
    }
}

static int try_enqueue(struct queue *q, unsigned i) {
    struct v4l2_buffer b = {.type=q->type, .index=i, .memory=V4L2_MEMORY_MMAP,
                            .field=V4L2_FIELD_NONE};
    struct v4l2_plane plane = {.length=q->bytes};
    plane_for(&b, &plane);
    if (q->type == V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE) plane.bytesused = q->bytes;
    if (q->type == V4L2_BUF_TYPE_VIDEO_OUTPUT) b.bytesused = q->bytes;
    return call(q->fd, VIDIOC_QBUF, &b);
}

static void enqueue(struct queue *q, unsigned i) {
    if (try_enqueue(q, i) < 0) { perror("VIDIOC_QBUF"); exit(1); }
}

static void allocate(struct queue *q, unsigned count) {
    struct v4l2_requestbuffers req = {.count=count, .type=q->type, .memory=V4L2_MEMORY_MMAP};
    IO(q->fd, VIDIOC_REQBUFS, &req);
    check(req.count >= count && req.count <= MAX_BUFS, "V4L2 buffer count");
    q->count = req.count;
    for (unsigned i = 0; i < req.count; i++) {
        struct v4l2_buffer b = {.type=q->type, .index=i, .memory=V4L2_MEMORY_MMAP};
        struct v4l2_plane plane = {0};
        plane_for(&b, &plane);
        IO(q->fd, VIDIOC_QUERYBUF, &b);
        if (V4L2_TYPE_IS_MULTIPLANAR(q->type)) {
            b.length = plane.length;
            b.m.offset = plane.m.mem_offset;
        }
        check(b.length >= q->bytes, "short V4L2 buffer");
        q->buf[i] = mmap(NULL, b.length, PROT_READ | PROT_WRITE, MAP_SHARED, q->fd, b.m.offset);
        check(q->buf[i] != MAP_FAILED, "mmap failed");
        if (!V4L2_TYPE_IS_OUTPUT(q->type)) enqueue(q, i);
    }
}

static struct v4l2_buffer dequeue(struct queue *q) {
    struct pollfd p = {.fd=q->fd, .events=V4L2_TYPE_IS_OUTPUT(q->type) ? POLLOUT : POLLIN};
    struct v4l2_buffer b = {.type=q->type, .memory=V4L2_MEMORY_MMAP};
    int r;
    do r = poll(&p, 1, 2500); while (r < 0 && errno == EINTR);
    if (r > 0 && (p.revents & POLLERR) && q->fd == camera_fd)
        return (struct v4l2_buffer){.flags=V4L2_BUF_FLAG_ERROR};
    if (r <= 0 || !(p.revents & p.events)) {
        fprintf(stderr, "queue stalled fd=%d type=%u events=%x\n", q->fd, q->type, p.revents);
        exit(1);
    }
    struct v4l2_plane plane = {0};
    plane_for(&b, &plane);
    if (call(q->fd, VIDIOC_DQBUF, &b) < 0) {
        if (q->fd == camera_fd && errno == EIO)
            return (struct v4l2_buffer){.flags=V4L2_BUF_FLAG_ERROR};
        perror("VIDIOC_DQBUF");
        exit(1);
    }
    if (q->fd == camera_fd && (b.flags & V4L2_BUF_FLAG_ERROR)) return b;
    if (V4L2_TYPE_IS_MULTIPLANAR(q->type)) {
        check(!plane.data_offset, "unexpected plane offset");
        b.bytesused = plane.bytesused;
        b.m.planes = NULL;
    }
    check(b.index < q->count && b.bytesused <= q->bytes &&
          !(b.flags & V4L2_BUF_FLAG_ERROR), "bad video buffer");
    return b;
}

// Four 16-bit lanes, each with one valid byte. Compact into a word.
static inline uint32_t pack4(uint64_t x) {
    x = (x | (x >> 8)) & UINT64_C(0x0000ffff0000ffff);
    return (uint32_t)(x | (x >> 16));
}

// RV64 little-endian. mmap buffers and 1080p row strides are 8-byte aligned.
static void convert(const uint8_t *restrict src, uint8_t *restrict y, int w, int h, int padded) {
    const uint64_t mask = UINT64_C(0x00ff00ff00ff00ff);
    uint8_t *uv = y + w*padded;
    for (int row = 0; row < h; row += 2) {
        for (int i = 0; i < w; i += 8) {
            uint64_t a[2], b[2];
            memcpy(a, __builtin_assume_aligned(src + 2*i, 8), 16);
            memcpy(b, __builtin_assume_aligned(src + 2*(w+i), 8), 16);
            uint64_t top = 0, bottom = 0, chroma = 0;
            for (int k = 0; k < 2; ++k) {
                top |= (uint64_t)pack4((a[k] >> 8) & mask) << (32*k);
                bottom |= (uint64_t)pack4((b[k] >> 8) & mask) << (32*k);
                uint64_t sum = (a[k] & mask) + (b[k] & mask) + UINT64_C(0x0001000100010001);
                chroma |= (uint64_t)pack4((sum >> 1) & mask) << (32*k);
            }
            memcpy(__builtin_assume_aligned(y + i, 8), &top, 8);
            memcpy(__builtin_assume_aligned(y + w+i, 8), &bottom, 8);
            memcpy(__builtin_assume_aligned(uv + i, 8), &chroma, 8);
        }
        y += w*2;
        uv += w;
        src += w*4;
    }
}

static uint64_t now_us(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000 + t.tv_nsec / 1000;
}

static void send_bytes(const void *data, size_t len) {
    const char *s = data;
    while (len) {
        ssize_t n = write(STDOUT_FILENO, s, len);
        if (n < 0 && errno == EINTR) continue;
        check(n > 0, "pipe closed");
        s += n;
        len -= n;
    }
}

// Read only the numeric encoder field written by the original ddc6e0b
// server. New firmware passes the target explicitly and handles changes.
static unsigned legacy_rate(unsigned fallback) {
    static struct stat last;
    const char *path = "/userdata/leafkvm/config.json";
    struct stat st;
    if (stat(path, &st) || (st.st_ino == last.st_ino && st.st_mtim.tv_sec == last.st_mtim.tv_sec &&
                            st.st_mtim.tv_nsec == last.st_mtim.tv_nsec)) return fallback;
    FILE *f = fopen(path, "r");
    if (!f) return fallback;
    char line[256];
    int in_encoder = 0;
    unsigned kbps;
    while (fgets(line, sizeof(line), f)) {
        if (!in_encoder) {
            if (strstr(line, "\"encoder\": {")) in_encoder = 1;
        } else if (strchr(line, '}')) break;
        else if (sscanf(line, " \"bitrate_kbps\": %u", &kbps) == 1) {
            if (kbps >= 100 && kbps <= 32767) fallback = kbps;
            break;
        }
    }
    last = st;
    fclose(f);
    return fallback;
}

// SG2002 CODA980 accepts BITRATE but its firmware keeps the same QP.
// Bound the output by updating the per-picture QP from measured bytes.
// Only the main thread touches this state, after the writer posts done.
static struct {
    unsigned kbps, frames;
    int qp;
    uint64_t bytes, start;
} rc_state;
static unsigned last_bytes;

static void set_qp(int fd, int qp) {
    if (qp < 18) qp = 18;
    if (qp > 51) qp = 51;
    if (rc_state.qp == qp) return;
    struct v4l2_control ctl = {.id=V4L2_CID_MPEG_VIDEO_H264_I_FRAME_QP, .value=qp};
    IO(fd, VIDIOC_S_CTRL, &ctl);
    ctl.id = V4L2_CID_MPEG_VIDEO_H264_P_FRAME_QP;
    IO(fd, VIDIOC_S_CTRL, &ctl);
    rc_state.qp = qp;
}

static void feedback(int fd, uint64_t ts, unsigned bytes) {
    if (hevc) return;
    if (!rc_state.start) {
        rc_state.start = ts;
        return;
    }
    rc_state.bytes += bytes;
    if (++rc_state.frames < 10 && ts - rc_state.start < 400000) return;
    uint64_t actual = rc_state.bytes * 8000;
    uint64_t budget = (ts - rc_state.start) * rc_state.kbps;
    int step = actual > budget * 2 ? 5 :
               actual * 10 > budget * 14 ? 3 :
               actual * 10 > budget * 11 ? 1 :
               actual * 10 < budget * 6 ? -2 :
               actual * 10 < budget * 9 ? -1 : 0;
    set_qp(fd, rc_state.qp + step);
    rc_state.start = ts;
    rc_state.frames = 0;
    rc_state.bytes = 0;
}

static void set_rate(int fd, unsigned kbps) {
    if (!hevc) {
        if (!rc_state.kbps) {
            struct v4l2_control disable = {.id=V4L2_CID_MPEG_VIDEO_MB_RC_ENABLE};
            IO(fd, VIDIOC_S_CTRL, &disable);
            disable.id = V4L2_CID_MPEG_VIDEO_FRAME_RC_ENABLE;
            IO(fd, VIDIOC_S_CTRL, &disable);
        }
        rc_state.kbps = kbps;
        rc_state.frames = rc_state.start = rc_state.bytes = 0;
        unsigned scaled = kbps;
        int qp = 36;
        while (scaled < 3000) { scaled *= 2; qp += 4; }
        while (scaled > 6000) { scaled /= 2; qp -= 6; }
        set_qp(fd, qp);
    }
    struct v4l2_control ctl = {.id=V4L2_CID_MPEG_VIDEO_BITRATE, .value=(int)kbps*1000};
    IO(fd, VIDIOC_S_CTRL, &ctl);
    IO(fd, VIDIOC_G_CTRL, &ctl);
    check(ctl.value == (int)kbps*1000, "bitrate rejected");
    fprintf(stderr, "target %u kbps\n", kbps);
    // Volatile readback for field diagnosis on the original firmware.
    if (!getenv("NANOKVM_KBPS")) {
        FILE *f = fopen("/run/nanokvm-rate", "w");
        if (f) {
            fprintf(f, "%ld %d\n", (long)getpid(), ctl.value / 1000);
            fclose(f);
        }
    }
}

static int profile;
static uint64_t conversion_us, age_us;
struct job {
    sem_t ready, done;
    struct queue *encoded, *raw;
    unsigned slot;
    uint64_t ts;
};

static void wait_sem(sem_t *sem) {
    int r;
    do r = sem_wait(sem); while (r && errno == EINTR);
    check(!r, "encoder synchronization");
}
static void output(struct queue *encoded, struct queue *raw, unsigned slot, uint64_t ts) {
    struct v4l2_buffer packet = dequeue(encoded);
    check(dequeue(raw).index == slot, "unexpected encoder buffer order");
    check(packet.bytesused > 0, "empty access unit");
    if (profile) {
        static unsigned frames;
        static uint64_t total;
        total += now_us()-ts;
        if (++frames % 60 == 0)
            fprintf(stderr, "frames=%u age=%lu convert=%lu pipeline=%lu us\n",
                    frames, age_us/frames, conversion_us/frames, total/frames);
    }
    last_bytes = packet.bytesused;
    send_bytes(&packet.bytesused, 4);
    send_bytes(&ts, 8);
    send_bytes(encoded->buf[packet.index], packet.bytesused);
    enqueue(encoded, packet.index);
}

// One hardware job at a time. Drain it independently of the next conversion.
static void *drain(void *arg) {
    struct job *j = arg;
    for (;;) {
        wait_sem(&j->ready);
        output(j->encoded, j->raw, j->slot, j->ts);
        sem_post(&j->done);
    }
    return NULL;
}

int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "--test")) {
        _Alignas(8) uint8_t src[16*4*2], out[16*6*3/2];
        for (unsigned i = 0; i < sizeof(src); ++i) src[i] = (i*127 + i/3) & 255;
        memset(out, 0, sizeof(out));
        convert(src, out, 16, 4, 6);
        for (int i = 0; i < 64; ++i)
            if (out[i] != src[i*2+1]) return 1;
        for (int i = 0; i < 32; ++i) {
            int j = (i/16)*64 + 2*(i%16);
            if (out[96+i] != (src[j]+src[j+32]+1)/2) return 1;
        }
        return 0;
    }
    profile = getenv("NANOKVM_PROFILE") != NULL;
    signal(SIGUSR1, request_idr);
    // Encode rate is tunable without a reflash; the CSI source runs free
    // and frames are sampled to this rate.
    const char *codec = getenv("NANOKVM_CODEC");
    hevc = codec && !strcmp(codec, "h265");
    int fps = hevc ? 30 : 60;
    const char *rate_env = getenv("NANOKVM_FPS");
    if (rate_env) {
        int requested = atoi(rate_env);
        if (requested >= 1 && requested <= 60)
            fps = requested;
    }
    const char *rate = getenv("NANOKVM_KBPS");
    unsigned kbps = rate ? (unsigned)atoi(rate) : legacy_rate(4000);
    check(kbps >= 100 && kbps <= 32767, "invalid bitrate");
    if (rate) {
        int flags = fcntl(STDIN_FILENO, F_GETFL);
        if (flags != -1) fcntl(STDIN_FILENO, F_SETFL, flags | O_NONBLOCK);
    }
    int cam = find_device(0), enc = find_device(1);
    camera_fd = cam;
    struct queue csi = format(cam, V4L2_BUF_TYPE_VIDEO_CAPTURE, V4L2_PIX_FMT_UYVY, W*2);
    struct queue raw = format(enc, hevc ? V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE : V4L2_BUF_TYPE_VIDEO_OUTPUT, V4L2_PIX_FMT_NV12, W);
    struct queue encoded = format(enc, hevc ? V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE : V4L2_BUF_TYPE_VIDEO_CAPTURE,
                                  hevc ? V4L2_PIX_FMT_HEVC : V4L2_PIX_FMT_H264, 0);
    int padded = raw.bytes == W*1088*3/2 ? 1088 : H;
    check(raw.bytes == (unsigned)(W*padded*3/2), "unexpected NV12 plane size");
    struct v4l2_streamparm timing = {.type=raw.type};
    timing.parm.output.timeperframe = (struct v4l2_fract){1, fps};
    IO(enc, VIDIOC_S_PARM, &timing);
    if (hevc) {
        struct v4l2_selection crop = {.type=V4L2_BUF_TYPE_VIDEO_OUTPUT,
            .target=V4L2_SEL_TGT_CROP, .r={0, 0, W, H}};
        IO(enc, VIDIOC_S_SELECTION, &crop);
        struct v4l2_control level = {.id=V4L2_CID_MPEG_VIDEO_HEVC_LEVEL,
            .value=fps > 30 ? V4L2_MPEG_VIDEO_HEVC_LEVEL_4_1 : V4L2_MPEG_VIDEO_HEVC_LEVEL_4};
        IO(enc, VIDIOC_S_CTRL, &level);
        struct v4l2_control rc = {.id=V4L2_CID_MPEG_VIDEO_FRAME_RC_ENABLE, .value=1};
        IO(enc, VIDIOC_S_CTRL, &rc);
    }
    struct v4l2_control gop = {.id=V4L2_CID_MPEG_VIDEO_GOP_SIZE, .value=fps};
    set_rate(enc, kbps);
    IO(enc, VIDIOC_S_CTRL, &gop);
    allocate(&csi, 4);
    allocate(&raw, 2);
    allocate(&encoded, 2);
    // Wave4 addresses NV12 chroma at the *cropped* height, despite
    // allocating 1088 rows. Starting UV at 1088 shifts it down 8 rows.
    if (hevc) padded = H;
    if (padded != H) {
        for (unsigned i = 0; i < raw.count; ++i) {
            memset(raw.buf[i] + W*H, 16, W*(padded-H));
            memset(raw.buf[i] + W*padded + W*H/2, 128, W*(padded-H)/2);
        }
    }
    IO(cam, VIDIOC_STREAMON, &csi.type);
    uint64_t next = 0;
    struct job job = {.raw=&raw, .encoded=&encoded};
    pthread_t writer;
    check(!sem_init(&job.ready, 0, 0) && !sem_init(&job.done, 0, 1) &&
          !pthread_create(&writer, NULL, drain, &job), "encoder worker");
    int started = 0;
    unsigned slot = 0;
    uint64_t check_at = 0, recovered = 0;
    for (;;) {
        struct v4l2_buffer frame = dequeue(&csi);
        uint64_t ts = now_us();
        if (frame.flags & V4L2_BUF_FLAG_ERROR) goto reset_csi;
        // While converting, CSI can fill every queued buffer. A full queue
        // stops advancing, so even its newest completed frame can be stale.
        // Return stale frames until CSI has delivered a recent one.
        uint64_t captured = (uint64_t)frame.timestamp.tv_sec * 1000000 +
                            frame.timestamp.tv_usec;
        int monotonic = (frame.flags & V4L2_BUF_FLAG_TIMESTAMP_MASK) ==
                        V4L2_BUF_FLAG_TIMESTAMP_MONOTONIC;
        if (ts < next || (monotonic && captured && ts > captured + 8000)) {
            if (try_enqueue(&csi, frame.index) < 0) goto reset_csi;
            continue;
        }
        const uint64_t period = 1000000u / fps;
        next = (next && ts - next < period ? next : ts) + period;
        check(frame.bytesused >= W*H*2, "incomplete CSI frame");
        convert(csi.buf[frame.index], raw.buf[slot], W, H, padded);
        if (try_enqueue(&csi, frame.index) < 0) goto reset_csi;
        uint64_t elapsed = profile ? now_us()-ts : 0;
        wait_sem(&job.done);
        feedback(enc, ts, last_bytes);
        if (profile) {
            conversion_us += elapsed;
            if (monotonic && ts >= captured) age_us += ts-captured;
        }
        if (ts >= check_at) {
            check_at = ts + (rate ? 100000 : 500000);
            unsigned requested = kbps;
            if (!rate) {
                requested = legacy_rate(kbps);
            } else {
                // A single writer sends little-endian u32 values to the pipe.
                uint32_t value;
                while (read(STDIN_FILENO, &value, sizeof(value)) == sizeof(value))
                    if (value >= 100 && value <= 32767) requested = value;
            }
            if (requested != kbps) {
                set_rate(enc, requested);
                kbps = requested;
            }
        }
        if (force_idr) {
            force_idr = 0;
            struct v4l2_control key = {.id=V4L2_CID_MPEG_VIDEO_FORCE_KEY_FRAME, .value=1};
            // Some CODA kernels expose only periodic IDR via GOP_SIZE.
            call(enc, VIDIOC_S_CTRL, &key);
        }
        enqueue(&raw, slot);
        if (!started) {
            IO(enc, VIDIOC_STREAMON, &encoded.type);
            IO(enc, VIDIOC_STREAMON, &raw.type);
            started = 1;
        }
        job.slot = slot;
        job.ts = ts;
        sem_post(&job.ready);
        slot ^= 1;
        continue;

reset_csi:
        // A CSI CRC/word-count error poisons the whole vb2 queue. Reset
        // only the input, preserving encoder references and the WebRTC pipe.
        // Let the supervisor handle persistent faults or a disconnected HDMI.
        check(!recovered || ts - recovered > 1000000, "repeated CSI fault");
        recovered = ts;
        IO(cam, VIDIOC_STREAMOFF, &csi.type);
        for (unsigned i = 0; i < csi.count; ++i) enqueue(&csi, i);
        IO(cam, VIDIOC_STREAMON, &csi.type);
        next = 0;
    }
}
