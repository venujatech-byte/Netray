# Netray

**Netray** is a modern, ultra-fast VPN, V2Ray/Xray, and SSH tunneling client built in Rust with the [Iced](https://iced.rs/) GUI toolkit.

## Editions & Platforms

Netray is available with first-class native support for both **Linux** and **Windows**:

- **[Netray Linux](file:///home/venujasilva/Documents/Coding/Netray)**:
  - Native Linux TUN routing (`ip tuntap`, `ip route`) with clean automatic teardown.
  - Desktop GNOME system proxy configuration via `gsettings`.
  - Process supervision via SIGTERM / SIGKILL.
  - Native XDG config directories (`~/.config/netray`).

- **[Netray Windows](file:///home/venujasilva/Documents/Coding/Netray/netray-windows/README.md)**:
  - Full transparent system routing via **WinTun** driver (`wintun.dll`).
  - Windows Registry system proxy automation (`Internet Settings`) with WinINet live notification.
  - Windows shutdown and updates stop only the Xray process started by Netray.
  - Native `%APPDATA%\Netray` persistence and portable mode support.
  - Automated launchers (`scripts/run.ps1`, `scripts/run.bat`).

## Features

- **Xray & V2Ray Core**: Full support for VLESS, VMess, Trojan, and Shadowsocks protocols.
- **Rootless & Privileged TUN Mode**: Seamless full-system virtual network interface routing with automatic teardown on stop.
- **Split-Tunneling Whitelist**: Bypass specific applications (e.g. `curl`, `chrome.exe`, `discord`) and URLs/domains/IPs (e.g. `*.internal.net`, `10.0.0.0/8`, `https://company.org`) directly without going through the V2Ray tunnel, working across both TUN and System Proxy modes on Linux and Windows.
- **System Proxy Integration**: Instant one-click system-wide SOCKS5/HTTP routing across Linux desktops and Windows.
- **SSH & HTTP Payload Injection**: Custom HTTP payload generator with Bug Host / SNI substitution and Direct SOCKS5 tunneling.
- **Modern UI**: Clean Material-inspired Dark aesthetic with Blue accent (`#2563EB`) and vector Lucide icons.
- **Zero-Allocation Hot Paths**: Static SVG bytecode caching, zero-copy configuration saving, and low memory footprint.

## Building & Running (Linux)

Ensure you have Rust (2021 edition). Development builds can use an installed `xray` on PATH; portable release packages include Xray-core.

```bash
# Check and run
cargo run

# Build portable, RPM, Debian, and Arch packages with bundled Xray-core
bash scripts/package-linux.sh 0.1.1
```

The packages are written to `dist/`. Install the RPM with `sudo dnf install ./dist/netray-0.1.1-1.x86_64.rpm`, the Debian package with `sudo apt install ./dist/netray-0.1.1-1.amd64.deb`, or the Arch package with `sudo pacman -U ./dist/netray-0.1.1-1-x86_64.pkg.tar.zst`. Each installer includes Netray and Xray, adds a desktop launcher, and preserves Xray's upstream license and source notice. Package architecture follows the build host; portable archives support Linux x86-64 and ARM64.

Settings shows daily uploaded and downloaded tunnel traffic. Xray traffic is sampled once per minute through its local Stats API; SSH relay bytes are counted when a connection closes. Direct Xray traffic is excluded. Daily totals are stored in `usage.json` beside the app configuration and are never included in the repository. A forced app shutdown can lose Xray traffic since its last sample.

Every push to `main` or `master` builds Windows and Linux packages and publishes a GitHub Release tagged `v0.1.<run number>`. Pull requests build both platforms without publishing a release.

## Building & Running (Windows)

Navigate to the `netray-windows/` directory:

```powershell
cd netray-windows
.\scripts\run.ps1
```

Or build release packages (MSI, Microsoft Store MSIX, and portable ZIP):
```bat
scripts\build.bat
```
See [docs/WINDOWS_STORE_PUBLISHING.md](docs/WINDOWS_STORE_PUBLISHING.md) for full Windows installer and Microsoft Store publishing details.

## Privileged TUN Capability on Linux (Optional)

To enable TUN interface creation without requiring `pkexec` password prompts on every start:

```bash
sudo setcap cap_net_admin,cap_net_bind_service=+ep /usr/local/bin/xray
```


## Linux tray behavior

The titlebar **−** button hides the window and keeps the tunnel running. Use the tray's **Show Netray** menu item to restore it, **Connect / Disconnect** to control the tunnel, or **Exit** to confirm shutdown. The titlebar **×** button also asks before stopping and exiting.

On Wayland, hiding closes the window surface while retaining the app state and tray, so the running window disappears from the dock. A pinned launcher stays in the dock. GNOME needs a StatusNotifier/AppIndicator extension to display the tray. If tray creation fails, the minimize button uses ordinary minimization so the window remains accessible.

The Linux build prefers X11/XWayland when `DISPLAY` is available. This works around an Iced 0.13 software-renderer helper window that otherwise appears as a second, generic dock icon on Wayland. Native Wayland remains a fallback when no X server is available; the helper-window issue still applies there.

The logs page has an **Auto-scroll** checkbox. Uncheck it to read older entries without being moved to the bottom.

**Startup verification** tries up to four HTTPS requests through the selected proxy outbound, alternating between `www.gstatic.com` and `connectivitycheck.gstatic.com`. If neither returns HTTP 204, Xray can remain active with an unverified status. TUN adapter status is checked separately.

**Ping** times an HTTP request to `http://www.gstatic.com/generate_204` through the active local proxy or a short-lived Xray process for an offline profile. It requires HTTP 204. A blocked endpoint can cause failure even when other destinations work.

For TUN startup, Netray resolves a hostname used by the proxy server through the system resolver and pins those IPs in Xray before the tunnel starts. This prevents Xray's DoH request from needing the proxy before it can connect to that same proxy; later DNS queries continue through the profile outbound. [Xray DNS requests follow routing rules](https://xtls.github.io/en/config/dns).
