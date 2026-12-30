<div align="center">

# Terebi

**Control your Android TV or Google TV from Telegram over local Wi-Fi, with screenshots, a remote pad, and app controls.**

[![Download Latest](https://img.shields.io/badge/Download-Latest_Release-89b4fa?style=for-the-badge&logo=github&logoColor=1e1e2e)](https://github.com/Praveensenpai/terebi/releases/latest)
[![Quick Start](https://img.shields.io/badge/Quick_Start-Install-a6e3a1?style=for-the-badge&logo=linux&logoColor=1e1e2e)](#quick-start)
[![Usage](https://img.shields.io/badge/Usage-Commands-cba6f7?style=for-the-badge&logo=telegram&logoColor=1e1e2e)](#usage)
[![Report Issue](https://img.shields.io/badge/Support-Issues-f38ba8?style=for-the-badge&logo=github&logoColor=1e1e2e)](https://github.com/Praveensenpai/terebi/issues)

![Release](https://img.shields.io/github/v/release/Praveensenpai/terebi?style=flat-square&color=cba6f7)
![Platform](https://img.shields.io/badge/Platform-Linux-FCC624?style=flat-square&logo=linux&logoColor=black)
![License](https://img.shields.io/badge/License-MIT-89b4fa?style=flat-square)

</div>

---

## <img src="https://api.iconify.design/lucide/monitor.svg?color=%23cba6f7" width="18" height="18" align="absmiddle" /> Showcase

<div align="center">
  <img src="assets/showcase.png" alt="terebi showcase" width="820" />
</div>

---

## <img src="https://api.iconify.design/lucide/sparkles.svg?color=%23cba6f7" width="18" height="18" align="absmiddle" /> Features

| | Feature | What it does |
| :---: | :--- | :--- |
| <img src="https://api.iconify.design/lucide/gamepad-2.svg?color=%2389b4fa" width="16" height="16" /> | **Phone Remote** | Use inline D-pad, Back, Home, Play/Pause, and Volume buttons in Telegram. |
| <img src="https://api.iconify.design/lucide/camera.svg?color=%23a6e3a1" width="16" height="16" /> | **Live Screenshots** | See what is playing on your TV right inside your chat. |
| <img src="https://api.iconify.design/lucide/power.svg?color=%23f38ba8" width="16" height="16" /> | **App Controls** | Launch, force-stop, or wipe data for stuck TV apps (with optional delay). |
| <img src="https://api.iconify.design/lucide/wifi.svg?color=%23f9e2af" width="16" height="16" /> | **Private & Local** | Talks straight to your TV over local Wi-Fi and accepts only your chat ID. |
| <img src="https://api.iconify.design/lucide/refresh-cw.svg?color=%23cba6f7" width="16" height="16" /> | **Auto Reconnect** | Reconnects quietly after TV sleep or reboots. |

---

## <img src="https://api.iconify.design/lucide/download.svg?color=%2389b4fa" width="18" height="18" align="absmiddle" /> Quick Start

```bash
curl -fsSL https://raw.githubusercontent.com/Praveensenpai/terebi/main/install.sh | bash
```

Set it up and update anytime:

```bash
terebi setup
terebi update
```

<details>
<summary>Build from source</summary>

```bash
git clone https://github.com/Praveensenpai/terebi.git
cd terebi && cargo build --release
install -Dm 755 target/release/terebi ~/.local/bin/terebi
```

</details>

---

## <img src="https://api.iconify.design/lucide/terminal.svg?color=%23a6e3a1" width="18" height="18" align="absmiddle" /> Usage

| Telegram | What it does |
| :--- | :--- |
| `/status` | Check the active app, title, and playback state |
| `/screen` | Send a live screenshot |
| `/remote` | Open the button remote |
| `/open`, `/kill`, `/clear` | Launch, force-stop, or erase app data |
| `/reboot`, `/poweroff` | Restart or turn off the TV (asks to confirm) |
| `/logs`, `/text` | View recent remote presses or visible text |

CLI shortcuts: `terebi status`, `terebi screen -o tv.png`, `terebi kill youtube`, `terebi daemon`.

Settings live in `~/.config/terebi/config.json` (managed by `terebi setup`).

---

## License

MIT License · [Praveensenpai](https://github.com/Praveensenpai)
