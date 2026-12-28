# Lunaris

A calm look at how your Linux PC is doing, with safe ways to tidy it.

![The Overview page: processor, graphics card, memory and main drive at a glance, with activity and temperatures below](docs/screenshots/overview.webp)

Lunaris sits in the tray, shows live numbers and tells you in plain words when something needs attention.
Nothing is removed, switched off or sent anywhere before you have seen exactly what will happen.

| Is this error a problem? | How are my drives? |
|---|---|
| ![The Problems page with log messages sorted into Worth a look, Harmless and Not sure](docs/screenshots/logs.webp) | ![The Drives page with one card per drive](docs/screenshots/drives.webp) |

| Where did the space go? | What can I safely clear? |
|---|---|
| ![The Storage page with drive bars and a folder map](docs/screenshots/storage.webp) | ![The Clean up page with ticked items and their sizes](docs/screenshots/cleanup.webp) |

<sub>The pictures show demo data.</sub>

## Install

For Arch-based systems (Arch, CachyOS, EndeavourOS and the like):

```bash
git clone https://github.com/akiranai/Lunaris
cd Lunaris
packaging/install.sh
```

It names what the build still needs, then installs Lunaris for you only, without administrator rights.
To remove it: `packaging/uninstall.sh`. [Requirements and details](docs/install.md)

## Safe by design

- It never runs as root. A password is asked for only when an action you chose needs it.
- It shows what it will remove and asks first; files go to the trash where possible.
- Your data stays on this PC. Only "Ask Claude", if you use it, sends text from your logs, and only the text
  you have seen first. [What leaves this PC](docs/privacy.md)

## More

[Every page and tool](docs/features.md) · [Troubleshooting](docs/install.md#troubleshooting) ·
[Development](docs/install.md#develop) · made to go with [Selene](https://github.com/akiranai/Selene) · [MIT](LICENSE)
