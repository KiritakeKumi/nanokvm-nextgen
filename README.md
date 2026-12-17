# NanoKVM Nextgen · SG2002 开发固件

面向 256 MiB、有线网络的 Sipeed NanoKVM。开发镜像使用 Buildroot、Linux 主线移植和 LeafKVM 控制器，当前实测硬件为 LT6911C、1080p HDMI 输入和 USB HID。

**这是开发镜像。** 首次启动请使用隔离的可信网络，及时修改系统和网页密码。刷写前备份原卡，优先使用备用 SD 卡。镜像不支持网页 OTA。

## 2026-12-18 进展

| 功能 | 验证范围 |
| --- | --- |
| H.264 | 已在 `ddc6e0b` 旧服务端配合新采集程序及兼容版网页上实测 |
| H.265 | 已验证 Wave4 板端编码、FFmpeg 解码和中途加入时的参数集补全。新版服务端与浏览器协商仍待整机验证 |
| 码率 | 已验证网页修改、驱动读回和相同输入下 H.264 实际输出变化 |
| 网络和系统 | 增加只读 eFuse 派生 MAC、BusyBox 有线网络管理和开发板信息，移除无线入口。固定 MAC 和网络切换待冷启动验证 |
| VPN | 预装 Tailscale 和 Latchet，默认关闭。已做模拟启动测试，真实入网及远程视频传输待验证 |

### 画面延迟和帧率

旧采集程序按顺序处理已积压的 CSI 缓冲区。稳定后取帧时帧龄中位数约 229 ms，格式转换约 62 ms，从 CSI 完帧到编码输出约 309 ms。新版丢弃超过 8 ms 的旧帧，使用 RV64 对齐读写转换 UYVY 到 NV12，以双缓冲和独立线程重叠转换、编码与输出。偶发 CSI 队列故障会先尝试重置输入，持续故障交给服务端重启。

| 1080p H.264 实测 | 初始版本 | 第一次优化 | 本次优化 |
| --- | ---: | ---: | ---: |
| Chrome 解码帧率 | 12 FPS | 29.9 FPS | 43.0 FPS |
| 网页显示间隔中位数 | 83.3 ms | 33.3 ms | 22.2 ms |
| 板端取帧至编码输出约耗时 | 80 ms | 30 ms | 40 ms |

最终兼容版网页在局域网内连续 35 秒解码 1504 帧，最长显示间隔 77.7 ms，未观察到丢包、解码丢帧或冻结。60 FPS 是 H.264 默认请求值，尚未达到稳定 60 FPS。高帧率下每帧耗时增加，按键到屏幕的完整延迟未实测。独立键盘测试中，浏览器按下 Caps Lock 到收到目标机开启灯回报为 9.4–12.6 ms，关闭灯回报在松键后 9.3–15.3 ms。

### 视频设置

- 在「设置 → 视频编码」调整共享目标码率，范围 0.1–32.767 Mbit/s。静止画面可能远低于目标。CODA980 单独写入 BITRATE 未能改变测试码流，因此使用实际编码字节数与时间预算反馈调节 I/P 帧量化参数。
- 固件前端的自动模式默认选择 H.264。显式选择 H.265 需要浏览器支持，存在不兼容查看器时共享流回退 H.264。Wave4 输入缓冲按 1088 行分配，裁剪至 1080 行，UV 从第 1080 行后开始。两种编码均为 4:2:0。
- 旧版服务端只能协商 H.264。单独构建兼容网页时，在固定版本 controller 根目录应用 `board/ota-off-ui.patch` 后执行 `python3 /path/to/firmware/backend/video_ui.py --legacy`，再进入 `ui` 执行 `npm ci && npm run build`。完整固件由构建脚本自动处理，无需额外应用补丁。
- 可通过服务端环境变量 `NANOKVM_FPS` 指定 1–60 FPS，H.265 默认 30 FPS。`NANOKVM_PROFILE=1` 每 60 帧向标准错误输出平均帧龄、转换及处理时间，单位微秒。

同一组 FFmpeg testsrc2 1080p30 合成图像，前 6 帧循环 10 次，H.264 目标 1、4、8 Mbit/s 分别输出 1.08、3.88、7.69 Mbit/s。目标 4 Mbit/s 时 H.265 输出 3.91 Mbit/s。该片段 H.264 与 H.265 的平均 PSNR 分别为 40.1 和 36.8 dB，结果仅适用于这组图像和参数。

## 构建和验收

推送 `main` 或手动运行 [SG2002 development firmware](https://github.com/KiritakeKumi/nanokvm-nextgen/actions/workflows/firmware.yml)。完整镜像由 `firmware` 作业生成，`bridge` 仅构建桥接芯片模块。[浏览器测试](https://github.com/KiritakeKumi/nanokvm-nextgen/actions/workflows/playback.yml) 使用合成 H.264 码流，不能代替真实 HDMI 和硬件编码测试。

1. 下载 `nanokvm-sg2002-dev`，解包后执行 `sha256sum -c SHA256SUMS`，再执行 `xz -dk nanokvm.img.xz`。镜像为 257 MiB，含 64 MiB FAT 和 192 MiB ext4。
2. 冷启动两次，核对 MAC 一致、DHCP 地址可达、系统信息正确。网页初始密码位于设备的 `/userdata/leafkvm/initial-password`。使用内核 NVMEM 驱动读 eFuse，直接访问时钟门控的寄存器可能使设备挂死。
3. 接入稳定的 1080p HDMI 信号，运行 `kvm-check`，验证动态画面、按键回显、切换码率、中途加入、HDMI 重连和多查看器。关注内核日志中的 CSI CRC、word-count 及编码器错误。
4. 仅在可信连接下配置 VPN。Latchet 需要加入密钥，保存在 `/userdata/latchet/join`，权限 0600。停用保留身份，更换密钥或清除凭据会删除设备上的节点状态。按实际节点名合并[策略示例](board/latchet-policy.example.json)，只授权指定节点的 TCP 80，WebRTC 媒体可达性需另行验证。

本地构建请在全新 Linux 检出目录按 [工作流](.github/workflows/firmware.yml) 安装依赖、Node 24 和 Rust RISC-V 目标，再执行 `bash scripts/build.sh`。固定上游版本和二进制校验值见 [构建脚本](scripts/build.sh)。公开分发前需核对各组件许可与源码提供义务。
