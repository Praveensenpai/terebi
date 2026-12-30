<div align="center">

# Terebi · テレビ

Use your computer as a remote for Android TV. Check the screen, close an app or send commands through Telegram.

[![Download](https://img.shields.io/badge/Download-89b4fa?style=flat&logo=github&logoColor=1e1e2e)](https://github.com/Praveensenpai/terebi/releases/latest) [![Get help](https://img.shields.io/badge/Get_help-cba6f7?style=flat&logo=github&logoColor=1e1e2e)](https://github.com/Praveensenpai/terebi/issues)

</div>

## Get started

You’ll need Android Debug Bridge (ADB) and a TV on your local network. Only approve debugging connections from computers you trust.

```bash
curl -fsSL https://raw.githubusercontent.com/Praveensenpai/terebi/main/install.sh | bash
```

## Try it out

Run `terebi setup` and follow the pairing prompts. Then use `terebi status` to check the connection or `terebi screen -o tv.png` to save a screenshot.

<details>
<summary>Telegram remote</summary>

Send these commands directly to your private bot:

| Command | Description | Inline Actions |
|---|---|---|
| `/status`, `/now` | View current TV app, media title, playing state, and display status | `[Kill App ]`, `[Erase All Data ]`, `[Screen ]`, `[Remote ]`, `[Refresh ]` |
| `/screen`, `/screenshot` | Take a live screenshot of the TV screen and send as a photo |  -  |
| `/kill` | Open the interactive App Murderer menu | Select from Hotstar, YouTube, Netflix, Stremio, SmartTube, etc. |
| `/kill [app]` | Force stop specific app (e.g. `/kill youtube`, `/kill netflix`, `/kill yt`) | Drops to home screen after termination |
| `/clear` | Browse all user-installed & launchable TV apps, most-used first | Paginated list prompting `Instant`, `5 mins`, `15 mins`, `30 mins`, or `1 hour` |
| `/clear [app] [delay]` | Erase app data now or schedule a delay (e.g. `/clear hotstar`, `/clear hotstar 15`, `/clear hotstar 1h`) | Prompts when to clear if omitted; supports `cancel` and `list` |
| `/cancelwipe` | Cancel all active scheduled app data wipes |  -  |
| `/logs` | Show the last 40 captured remote key presses |  -  |
| `/log on` \| `/log off` | Start, stop, or check remote key capture |  -  |
| `/text` | Read the text currently visible on screen (best effort) |  -  |
| `/remote` | Render virtual D-pad remote control keypad | Directional arrows, OK, Home, Back, Volume +/-, Pause, Mute |
| `/reboot` | Reboot the TV over ADB; requests a one-tap confirmation | `[Reboot Now ]`, `[Cancel ]` |
| `/poweroff` | Power the TV off; falls back to the power key (sleep) if the firmware refuses | `[Power Off Now ]`, `[Cancel ]` |
| `/open [app]` | Launch TV application (e.g. `/open hotstar`, `/open youtube`, `/open stremio`) |  -  |
| `/help` | Display quick commands guide |  -  |

</details>

<details>
<summary>Terminal commands</summary>

`terebi` also functions as a standalone command-line tool:

```bash
# Interactive setup wizard
terebi setup

# Start the background Telegram daemon
terebi daemon

# Inspect TV status from terminal
terebi status

# Capture TV screenshot to disk
terebi screen -o tv_preview.png

# Force stop an app via CLI
terebi kill youtube

# Erase all app data like a fresh install (pm clear)
terebi clear hotstar
terebi clear hotstar --delay 15

# Show the newest remote-key log
terebi logs --lines 40

# Read the text currently visible on screen
terebi text

# List installed third-party apps, most recently used first
terebi apps

# Launch an app
terebi open hotstar

# Send a remote keypress (up, down, left, right, ok, back, home, pause, volup, voldown, mute)
terebi remote home

# Reboot the TV
terebi reboot

# Power the TV off (falls back to sleep if the firmware refuses)
terebi poweroff

# Test connection to TV ADB
terebi connect
```

</details>

<details>
<summary>Run in the background</summary>

`terebi` runs as an unprivileged user daemon managed by `systemd`. Useful operations:

| Action | Command |
|---|---|
| **Check service status** | `systemctl --user status terebi.service` |
| **Start service** | `systemctl --user start terebi.service` |
| **Stop service** | `systemctl --user stop terebi.service` |
| **Restart service** | `systemctl --user restart terebi.service` |
| **Enable on boot** | `systemctl --user enable terebi.service` |
| **Disable from boot** | `systemctl --user disable terebi.service` |
| **Stream live watchdog logs** | `journalctl --user -u terebi.service -f` |

</details>

<details>
<summary>Settings</summary>

Settings are stored at `$XDG_CONFIG_HOME/terebi/config.json` (`~/.config/terebi/config.json` by default). Running setup again backs up the previous file to `config.json.bak`:

```json
{
  "bot_token": "YOUR_TELEGRAM_BOT_TOKEN",
  "chat_id": "YOUR_TELEGRAM_CHAT_ID",
  "tv_ip": "192.168.1.50",
  "tv_port": 5555,
  "friendly_name": "Living Room TV",
  "logging": {
    "enabled": false,
    "dir": "~/.local/share/terebi/logs"
  }
}
```

| Key | Type | Meaning |
|---|---|---|
| `bot_token` | string | Telegram bot token from BotFather |
| `chat_id` | string | The only chat allowed to control the TV |
| `tv_ip` | string | TV address, or `auto` to discover it on the LAN |
| `tv_port` | number | ADB port, normally `5555` |
| `friendly_name` | string | Name shown in Telegram cards |
| `logging.enabled` | bool | Start remote-key capture when the daemon boots |
| `logging.dir` | string | Log directory; `~/` is expanded. Files are `YYYY-MM-DD.log` |

`/log on` and `/log off` override `logging.enabled` at runtime without editing the file.

Run `terebi setup` at any time to reconfigure credentials interactively.

</details>

[License](LICENSE)
