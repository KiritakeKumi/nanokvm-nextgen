# NanoKVM NG

## 项目组成

| 部分 | 链接 |
| --- | --- |
| Linux 内核 | [RevySR Linux](https://github.com/RevySR/linux/tree/a4295508e48e8e8110d29f4f2984c45db6f65c62) · [SG2002 移植补丁](https://github.com/georgewhewell/nixos-nanokvm/tree/d51b3a30d6f04be867ba68a4e5888fc125deecb6/pkgs/sg2002/linux-mainline/patches) · [NanoKVM 板级配置](board/) |
| Web UI | [LeafKVM 前端](https://github.com/leafkvm/controller/tree/590ead91eecdbcd8f69690f6ef1052a6576bf501/ui) |
| 服务端与视频采集 | [LeafKVM Rust 服务端](https://github.com/leafkvm/controller/tree/590ead91eecdbcd8f69690f6ef1052a6576bf501/crates/leafkvm-server) · [本仓库的 SG2002 适配](backend/) |
| 根文件系统与镜像 | [Buildroot](https://github.com/buildroot/buildroot/tree/0141ca3fa5302c0c3c583cb898bd3f8792bced69) · [固件构建脚本](scripts/build.sh) |

## 上手操作

1. **刷入 TF 卡。** 从 Releases 下载解包后用 `SHA256SUMS` 核对 `nanokvm.img.xz`，再解压得到 `nanokvm.img`。备份 TF 卡上的数据，用 balenaEtcher 等工具把镜像写入整张卡，然后插入 NanoKVM，接上网线并开机。
2. **通过 SSH 获取 Web UI 初始密码。** 在路由器的 DHCP 列表中找到 NanoKVM 的 IP，将下面的示例 IP 换成实际地址。SSH 用户名和初始密码均为 `root`。首次登录后及时运行 `passwd` 修改 root 密码。

   ```sh
   ssh root@192.168.1.100
   passwd
   cat /userdata/leafkvm/initial-password
   ```

   在浏览器中打开 `http://<NanoKVM-IP>`，使用上一步读到的 Web UI 初始密码登录。

## 当前功能

- **视频编解码** 支持 H265/H264 由 \Revy/ 老师提供的内核实现 (V4L2 H.264可以60fps，H.265受编解码器性能限制只能30fps)
- **USB HID** 支持通过 Web UI 向目标机发送键盘和鼠标输入。
- **OLED 屏幕** 因长期使用后出现烧屏（发布至今已三年）没用什么使用价值，已在固件中禁用。
- **远程组网/穿透** Tailscale 和 Latchet 均可正常使用。
