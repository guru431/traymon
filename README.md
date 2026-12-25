<p align="center">
  <img src="docs/screenshots/traymon.png" alt="TrayMon" width="88" height="88">
</p>

<h1 align="center">TrayMon</h1>

<p align="center">
  <strong>Hardware monitoring in the Windows system tray.</strong><br>
  One number per icon. Check load, temperatures and free space without switching windows.
</p>

<p align="center">
  <a href="README.md"><strong>English</strong></a> · <a href="README.ru.md">Русский</a><br>
  <a href="#features">Features</a> · <a href="#screenshots">Screenshots</a> ·
  <a href="#getting-started">Getting started</a> · <a href="#documentation">Documentation</a>
</p>

<p align="center">
  <img alt="Windows x64" src="https://img.shields.io/badge/platform-Windows_x64-0078D4">
  <a href="TrayMonR/"><img alt="TrayMonR in Rust" src="https://img.shields.io/badge/TrayMonR-Rust-B54A21"></a>
  <a href="TrayMonN/"><img alt="TrayMonN in .NET" src="https://img.shields.io/badge/TrayMonN-.NET-512BD4"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-087F72"></a>
</p>

[![Eight example icons showing CPU load, RAM, GPU load, VRAM, GPU and SSD temperatures, network traffic and free space on C:](docs/screenshots/icons.png)](docs/screenshots/icons.png)

The yellow **82** warns that the GPU has passed its 80 °C threshold. The red **18** means only 18 GB are free on a 512 GB drive. One corner mark indicates a warning and two indicate a critical alert. The icons above are enlarged and labeled. Hover in the tray to see units and details.

Prefer a single icon? Keep just the **summary**. It tracks alerts even from hidden sensors and shows **ок** when all is well. A gray dash means there are no readings it can assess. Click it to see which readings need attention first.

> Both editions have a Russian interface. This page includes the Russian menu labels so you can follow along. The screenshots use demo readings.

## Features

| Monitor | What you can see |
| --- | --- |
| CPU and memory | Processor load, CPU package temperature, RAM usage and uptime |
| NVIDIA GPUs | Load, VRAM usage, temperature and fan speed for each card via NVML |
| Storage | Drive temperatures, NVMe wear, read/write rates, free space and SMART status for supported disks behind RAID via `smartctl.exe` |
| Network | Traffic per adapter, separate upload and download rates and link utilization |
| Cooling and power | Motherboard fans, laptop battery charge and UPS status via SNMP |

### Reading the tray

- **Hover** for details. For load, temperatures and other frequently sampled values, the tooltip includes the minimum, average and maximum over the last five minutes.
- **Click** a regular icon to see readings grouped by hardware. Click the summary icon to rank them by severity. Press **F5** for an updated snapshot.
- **Right-click** to choose visible icons, rename a sensor or change colors and thresholds. Preview the actual icons at 16, 24 and 32 pixels.
- **Set alerts** for low disk space or a stopped fan. Mark a sensor as required to get notified when its readings disappear and return. A gray dash flags missing data. The tooltip explains why.
- **Check what happened later.** Review events in the Windows Application log, enable CSV logging or preview a redacted diagnostic report before sharing it.

### Monitoring overhead

TrayMon polls slower sensors less often and skips redraws when the displayed number and color stay the same. In [one 120-second measurement](docs/guide.md#monitoring-overhead) with 17 icons, the **TrayMonN** process used **0.52% of one CPU core** and **48 MB of private memory**. This figure excludes the cost of drawing the tray in Explorer. Hardware and icon selection affect the results. [TrayMonR measurements](docs/rust-verification.md) cover a different setup.

## Screenshots

Click an image to open it at full size. The [gallery](docs/screenshots/README.md) includes both threshold dialogs and the menu paths for each screen.

| Choose tray icons · TrayMonR | Preview colors and alert states · TrayMonN |
| --- | --- |
| [![Icon picker with CPU, GPU, drive and network readings](docs/screenshots/traymonr-picker.png)](docs/screenshots/traymonr-picker.png) | [![Appearance dialog with normal, warning, critical and missing readings](docs/screenshots/traymonn-appearance.png)](docs/screenshots/traymonn-appearance.png) |
| **Alerts by severity · TrayMonR** | **Redacted report · TrayMonN** |
| [![Summary with a hot GPU and a nearly full drive](docs/screenshots/traymonr-summary.png)](docs/screenshots/traymonr-summary.png) | [![Report preview with numbered sources and alert transitions](docs/screenshots/traymonn-report.png)](docs/screenshots/traymonn-report.png) |

## Getting started

Choose one edition for **Windows 10 or 11 (x64)**. Both offline installers include the runtime they need. The release executables request administrator rights. Run one copy per Windows session.

| Edition | When to choose it |
| --- | --- |
| **TrayMonR** · Rust / Win32 | The installer includes a .NET provider for the full sensor set. The standalone EXE in `native.zip` runs without .NET. It omits CPU temperature, motherboard fans, NVMe wear, RAID disks and the built-in autostart controls. |
| **TrayMonN** · C# / WinForms | Choose the .NET app for direct access to the full sensor set in one process. Its portable build requires the .NET Desktop Runtime 8 x64 or a compatible later version. |

> **Before first launch**, review the [WinRing0 driver risk](docs/guide.md#limitations) (CVE-2020-14979). LibreHardwareMonitor uses this driver for CPU temperature, motherboard fans and NVMe wear. Windows may block it. To keep it unloaded, set `UseSensorDriver` to `false` under `Sensors` in `TrayMon.json`.

### Install and choose your icons

1. Run `TrayMonR-<version>-Setup-x64.exe` or `TrayMonN-<version>-Setup-x64.exe`. Keep the default folder under `Program Files` if you want automatic startup at sign-in. To build an installer from source, see [Build](#build).
2. Leave **Выбрать показатели при первом запуске** (choose readings on first launch) checked. Select the metrics you want beside the clock. If Windows hides them, drag them out of the tray overflow.
3. To change the selection later, right-click an icon. In TrayMonR choose **Показывать значки…** (show icons). In TrayMonN choose **Показывать значки → Выбрать из списка…** (show icons → choose from list).

In either edition, right-click a row or press **Shift+F10** to configure that reading. The summary switches between groups and severity. [Moving to another computer](docs/guide.md#moving-to-another-computer) and [finding hidden icons](docs/guide.md#if-icons-are-missing) cover changes in hardware and tray layout.

If another installation already starts at sign-in, check the path before confirming a replacement in the menu. Approval applies only to the command shown.

For `Tools.Smartctl` and `Log.Path`, use a full path or a path relative to the program folder. Updates and removal leave other accounts’ startup tasks intact.

To switch editions, close TrayMon and copy `TrayMon.json` into the new program folder before starting it. Keep this file private. It can contain device serial numbers and SNMP settings. For an issue report, open **Программа → Диагностика…** (program → diagnostics) and preview the redacted copy.

### Build

From the repository root in PowerShell, run the command for your edition. Offline installers require the **.NET 10 SDK** and **Inno Setup 6.7.4+**. TrayMonR also needs stable Rust, Cargo and a Windows linker.

```powershell
.\installer\Build.ps1 -Edition TrayMonR
.\installer\Build.ps1 -Edition TrayMonN
```

Look for the installer in `out\TrayMonR` or `out\TrayMonN`.

For **portable builds**, run one command and keep all the files in the resulting archive or folder together.

- **TrayMonR** — `.\TrayMonR\Build.ps1` creates `out\TrayMonR\native.zip`.
- **TrayMonR with the sensor provider** — `.\TrayMonR\Build.ps1 -WithProvider` creates `out\TrayMonR\portable.zip`. The provider needs the .NET 8 SDK to build and the .NET 8 x64 runtime or a compatible later version to run.
- **TrayMonN** — with the .NET 8 SDK, run `dotnet publish TrayMonN/TrayMonN.csproj -c Release -o out/TrayMonN/portable`.

## Documentation

- [TrayMonN user guide](docs/guide.md) · [Readings and default thresholds](docs/guide.md#what-it-shows) · [Settings](docs/guide.md#settings) · [Diagnostics and tests](docs/guide.md#building-and-checking)
- [TrayMon.json schema](shared/TrayMon.schema.json) · [Screenshot gallery](docs/screenshots/README.md)
- In Russian · [TrayMonR packages and controls](TrayMonR/README.md) · [TrayMonN installation](TrayMonN/README.md) · [Design notes](docs/design-notes.md) · [Measuring CPU use](docs/measuring.md)

TrayMon is available under the [MIT license](LICENSE).

## Contributors

[Codex](https://github.com/codex) and [Claude](https://github.com/claude) assist with this project.
