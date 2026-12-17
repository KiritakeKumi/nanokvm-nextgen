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
#include <unistd.h>

enum { W = 1920, H = 1080, FPS = 15, MAX_BUFS = 8 };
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

static int find_device(int encoder) {
    for (int n = 0; n < 64; n++) {
        char path[32];
        snprintf(path, sizeof(path), "/dev/video%d", n);
        int fd = open(path, O_RDWR | O_NONBLOCK | O_CLOEXEC);
        if (fd < 0) continue;
        struct v4l2_capability cap = {0};
        struct v4l2_fmtdesc fmt = {.type = V4L2_BUF_TYPE_VIDEO_CAPTURE};
        if (!call(fd, VIDIOC_QUERYCAP, &cap) &&
            !strcmp((char *)cap.card, encoder ? "CODA980" : "SG2002 CSI capture")) {
            // CODA980 decoder and encoder have the same card name.
            while (!call(fd, VIDIOC_ENUM_FMT, &fmt)) {
                if (fmt.pixelformat == (encoder ? V4L2_PIX_FMT_H264 : V4L2_PIX_FMT_UYVY)) {
                    fprintf(stderr, "%s: %s\n", path, cap.card);
                    return fd;
                }
                fmt.index++;
            }
        }
        close(fd);
    }
    check(0, encoder ? "CODA980 H.264 encoder unavailable" : "CSI capture unavailable");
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

static void enqueue(struct queue *q, unsigned i) {
    struct v4l2_buffer b = {.type=q->type, .index=i, .memory=V4L2_MEMORY_MMAP,
                            .field=V4L2_FIELD_NONE};
    if (q->type == V4L2_BUF_TYPE_VIDEO_OUTPUT) b.bytesused = q->bytes;
    IO(q->fd, VIDIOC_QBUF, &b);
}

static void allocate(struct queue *q, unsigned count) {
    struct v4l2_requestbuffers req = {.count=count, .type=q->type, .memory=V4L2_MEMORY_MMAP};
    IO(q->fd, VIDIOC_REQBUFS, &req);
    check(req.count >= count && req.count <= MAX_BUFS, "V4L2 buffer count");
    q->count = req.count;
    for (unsigned i = 0; i < req.count; i++) {
        struct v4l2_buffer b = {.type=q->type, .index=i, .memory=V4L2_MEMORY_MMAP};
        IO(q->fd, VIDIOC_QUERYBUF, &b);
        check(b.length >= q->bytes, "short V4L2 buffer");
        q->buf[i] = mmap(NULL, b.length, PROT_READ | PROT_WRITE, MAP_SHARED, q->fd, b.m.offset);
        check(q->buf[i] != MAP_FAILED, "mmap failed");
        if (q->type == V4L2_BUF_TYPE_VIDEO_CAPTURE) enqueue(q, i);
    }
}

static struct v4l2_buffer dequeue(struct queue *q) {
    struct pollfd p = {.fd=q->fd, .events=q->type == V4L2_BUF_TYPE_VIDEO_OUTPUT ? POLLOUT : POLLIN};
    struct v4l2_buffer b = {.type=q->type, .memory=V4L2_MEMORY_MMAP};
    int r;
    do r = poll(&p, 1, 2500); while (r < 0 && errno == EINTR);
    check(r > 0 && (p.revents & p.events), "V4L2 queue stalled");
    IO(q->fd, VIDIOC_DQBUF, &b);
    check(b.index < q->count && b.bytesused <= q->bytes &&
          !(b.flags & V4L2_BUF_FLAG_ERROR), "bad video buffer");
    return b;
}

// Chroma is horizontally subsampled already. Average adjacent rows for 4:2:0.
static void convert(const uint8_t *restrict src, uint8_t *restrict y, int w, int h) {
    uint8_t *uv = y + w*h;
    for (int row = 0; row < h; row += 2) {
        for (int i = 0; i < w; i++) {
            y[i] = src[i*2+1];
            y[w+i] = src[(w+i)*2+1];
            uv[i] = (src[i*2] + src[(w+i)*2] + 1) / 2;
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

int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "--test")) {
        uint8_t src[] = {10,1,20,2,30,3,40,4, 12,5,22,6,32,7,42,8};
        uint8_t out[12], expected[] = {1,2,3,4,5,6,7,8,11,21,31,41};
        convert(src, out, 4, 2);
        return memcmp(out, expected, sizeof(out)) != 0;
    }
    signal(SIGUSR1, request_idr);
    int cam = find_device(0), enc = find_device(1);
    struct queue csi = format(cam, V4L2_BUF_TYPE_VIDEO_CAPTURE, V4L2_PIX_FMT_UYVY, W*2);
    struct queue raw = format(enc, V4L2_BUF_TYPE_VIDEO_OUTPUT, V4L2_PIX_FMT_NV12, W);
    struct queue avc = format(enc, V4L2_BUF_TYPE_VIDEO_CAPTURE, V4L2_PIX_FMT_H264, 0);
    check(raw.bytes == W*H*3/2, "unexpected NV12 plane size");
    struct v4l2_streamparm rate = {.type=raw.type};
    rate.parm.output.timeperframe = (struct v4l2_fract){1, FPS};
    IO(enc, VIDIOC_S_PARM, &rate);
    struct v4l2_control bitrate = {.id=V4L2_CID_MPEG_VIDEO_BITRATE, .value=4000000};
    struct v4l2_control gop = {.id=V4L2_CID_MPEG_VIDEO_GOP_SIZE, .value=FPS};
    IO(enc, VIDIOC_S_CTRL, &bitrate);
    IO(enc, VIDIOC_S_CTRL, &gop);
    allocate(&csi, 4);
    allocate(&raw, 2);
    allocate(&avc, 2);
    IO(cam, VIDIOC_STREAMON, &csi.type);
    uint64_t next = 0;
    int started = 0;
    for (;;) {
        struct v4l2_buffer frame = dequeue(&csi);
        uint64_t ts = now_us();
        if (ts < next) {
            enqueue(&csi, frame.index);
            continue;
        }
        next = (next && ts - next < 1000000/FPS ? next : ts) + 1000000/FPS;
        check(frame.bytesused >= W*H*2, "incomplete CSI frame");
        convert(csi.buf[frame.index], raw.buf[0], W, H);
        enqueue(&csi, frame.index);
        if (force_idr) {
            force_idr = 0;
            struct v4l2_control key = {.id=V4L2_CID_MPEG_VIDEO_FORCE_KEY_FRAME, .value=1};
            // Some CODA kernels expose only periodic IDR via GOP_SIZE.
            call(enc, VIDIOC_S_CTRL, &key);
        }
        enqueue(&raw, 0);
        if (!started) {
            IO(enc, VIDIOC_STREAMON, &avc.type);
            IO(enc, VIDIOC_STREAMON, &raw.type);
            started = 1;
        }
        struct v4l2_buffer packet = dequeue(&avc);
        dequeue(&raw);
        check(packet.bytesused > 0, "empty H.264 access unit");
        // Little-endian RV64: u32 size, u64 CLOCK_MONOTONIC microseconds.
        send_bytes(&packet.bytesused, 4);
        send_bytes(&ts, 8);
        send_bytes(avc.buf[packet.index], packet.bytesused);
        enqueue(&avc, packet.index);
    }
}
