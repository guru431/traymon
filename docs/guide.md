# TrayMonN user guide

[TrayMon overview](../README.md) · **English** · [Русский](guide.ru.md)

[Readings](#what-it-shows) · [Settings](#settings) · [Data sources](#where-the-data-comes-from) ·
[Installation](#installing) · [Build and diagnostics](#building-and-checking) · [Limitations](#limitations)

This guide covers the .NET edition. See [Getting started](../README.md#getting-started) for both installers,
the [TrayMonR guide](../TrayMonR/README.md) for the Rust packages (in Russian) and
[TrayMonR measurements](rust-verification.md) for the separate Rust runs.
Run the commands below from the repository root.

## Monitoring overhead

| | CPU | Private RAM |
|---|---|---|
| **TrayMonN** (17 icons) | **0.52 %** of a core | 48 MB |
| HWiNFO64 | 15.8 % | 19 MB |
| AIDA64 | 13.7 % | 25 MB |

This comparison used one machine, 17 icons per application and the same 120-second window.
Each CPU figure is the change in that process’s `TotalProcessorTime` as a fraction of one core.
TrayMonN used the least CPU time and the most private memory in this run.

Windows Explorer draws the tray. Its CPU time is separate and depends on how often the icons change.
See the [measurement procedure](measuring.md) for how to account for it. In **Программа → Диагностика…**
(Program → Diagnostics), the total processor time measures CPU use. Tick and background poll durations
also include time spent waiting for sockets, external processes and locks.

## What it shows

One icon, one number. The plate colour identifies the metric, so icons are told apart
without reading them. No two plates are alike, except disks behind a RAID controller, which
deliberately share the colour of directly attached disks:

| Icon | Value | Plate | Yellow / red at |
|---|---|---|---|
| CPU | load, % | violet | 70 / 85 % |
| °C | hottest available CPU package temperature | muted violet | 75 / 85 °C |
| RAM | used, GB | teal | 88 / 95 % of capacity |
| GPU ×N | core load, % | maroon | 75 / 90 % |
| VRAM ×N | video memory used, GB | green | 75 / 90 % of capacity |
| °C ×N | GPU temperature | blue | 80 / 90 °C |
| rpm ×N | graphics card fan (slowest of its fans) | dark magenta | standstill (0) |
| °C ×N | temperature of each disk | orange | 60 / 70 °C, or the drive's own limits when it reports them; or NVMe wear exhausted |
| °C ×N | temperature of each disk behind RAID | orange | 55 / 65 °C, or a bad SMART verdict |
| rpm ×N | speed of each motherboard fan | magenta | standstill (0) |
| NET ×N | throughput per adapter, Mbit/s (in + out; Gbit/s past 10000, unit in the caption) | azure | 70 / 90 % of the link |
| C: D: … | volume throughput, MB/s (read + write; GB/s past 10000) | brown | never highlighted |
| GB ×N | free space per volume, GB (TB past 1000 GB, unit in the caption) | olive | 85 / 95 % used, or less than a configured number of GB left |
| UPS | UPS battery charge, % | steel | 50 / 25 % charge, on battery, bypass, AVR, eco mode or a worn battery |
| BAT | laptop battery charge, % | moss | 40 / 15 % charge while on battery |
| h | uptime in hours, days from 99 h (`4д`, capped at `999+`) | slate | never highlighted |
| ! | worst state across all icons | dark cyan | 78 / 100 arbitrary units |

A positive amount below 1 GB appears as `<1` with MB in the tooltip and notification.
Only zero shows as `0`. The summary and CSV retain hours and GB.

The summary scale is built so that **78 is any metric's own yellow threshold and 100 is its own
red**, whatever those thresholds are set to. The number is in those arbitrary units, not a
percentage of anything; the colour is taken straight from the worst state among the other icons,
so the summary plate is always exactly the worst plate in the tray. Above 100 the number says by
how much the red line has been passed. A reading enters the ranking once its alert level is known.
If none qualify, the summary shows a grey dash. Its tooltip counts missing required sources,
including those that have never answered since startup. The worst metric, "ПОРОГ
ПРЕВЫШЕН" and that count come first, the scale legend last: a tooltip is cut at 127 characters.

Each icon has its own tooltip with the detail: gigabytes, percent and commit charge for RAM,
read and write separately plus the three heaviest I/O processes for a volume, exact rpm and duty
for a fan, in and out separately for the network in both megabits and megabytes plus the
percentage of the link. The minimum, mean and maximum of the last five minutes are shown where
at least two samples fall in the window (loads, temperatures, fan speeds, network). For free space,
which is polled every five minutes, the line only appears if two samples fall in the window. Volume throughput (its
tooltip needs the room for three processes), uptime, the UPS and the summary icon have no such line.

The network gets one icon per physical adapter, captioned with its description. PDH writes that
description with square brackets — `Intel[R] Wi-Fi 6E AX211 160MHz` — and the id in
`TrayMon.json` matches. Virtual switches, tunnels and Bluetooth do not count. An empty Ethernet
socket next to a working Wi-Fi gets no icon at all. Link utilisation is the busier direction,
not the sum of both: a link is full duplex, so 45 % each way is a quiet line, not 90 %.

**An icon goes grey and shows "—" when its source falls silent,** and the tooltip says why and
what it last showed: "no link — cable unplugged, last 12 at 14:20", "administrator rights are
needed", "the agent answers but carries no battery-charge OID". "The adapter is gone" and "there
is no link" are different answers and are told apart. A frozen last value is the worst kind of
failure for a monitor: "network 0 Mbit/s" and "the cable is unplugged" would look identical, and
only one of them is true.

**A stalled poll turns the icon grey too.** TrayMon timestamps background readings. A reading
expires after twice the longer of the polling period and the current tick interval, plus 30 seconds.
The tooltip reports the age of the last reading. Diagnostics shows the age of each reading
and when the next poll is due.

**Sleep is not a source going away.** The clock data age is measured by runs on through sleep, so
the first tick after a wake-up saw every background snapshot as hours old: disks, RAID, fans and
the UPS went grey, required ones reported their data lost and back, and after a night longer than
a day their slots gave their GUIDs back. Their icons now wait for the first answer after the wake-up
(no longer than the usual freshness limit), and the day before a GUID is released excludes sleep.

The numbers are coarse on purpose — fan speeds in thousands (`0.6` means 586 rpm), volume
throughput, free space and network in whole units. Every changed digit costs a repaint and a
call into the shell: five icons flickering through decimals measured at +0.66 % of a core,
three times the price of collecting the data itself. Decimals live in the tooltip. The icon and
the tooltip round the same way (away from zero), or the same tick would draw `50` on a plate
whose tooltip said `51 %`.

**The network is counted in megabits, not megabytes.** Megabits are the unit a link is rated
in (Wi-Fi connects at 1200 Mbit/s, a port at 2.5 Gbit/s) and the only unit in which background
load is visible at all — exactly eight times more sensitive. In whole numbers `0` ends at
62 KB/s instead of 500 KB/s: browser and mail chatter (30 KB/s) is invisible in both, but
anything above a trickle shows up in megabits. Megabits are decimal (10⁶ bits), like the link
speed, so a gigabit port prints as `1000` rather than `954`.

**Plate colour has hysteresis:** an alarm is raised immediately and cleared only once the value
has fallen 3 % of the scale below the threshold. Otherwise a CPU hovering around 70 % against a
threshold of 70 repaints the icon every tick — and a repaint plus a call into the shell is the
most expensive thing this program does. **The level is decided in one place** and used for the
plate, the balloon, the event-log entry and the summary icon alike: there used to be three, so
85 → 82.9 against 70/85 left the icon red while the summary turned yellow, and a value
oscillating around a threshold wrote "entered the red" into the journal again and again for an
icon that never left it. Step conditions — gigabytes left on a volume, "under five minutes" on the
UPS — lift the plate straight to the threshold, where that margin never applies, so they carry
their own: once fired, the gigabyte condition clears at max(1 GB, 3 %) above its limit and the UPS
one at five and a half minutes. Without it 9.9 ↔ 10.1 GB against a limit of 10 notified on every poll.

**Fans, the UPS, the battery and free space have inverted severity:** a stopped fan is alarming,
not a fast one; a low charge, not a high one; little free space, not a lot. Going onto battery
turns the plate red at any charge. The plate also turns yellow on bypass, during AVR or eco mode,
and when the UPS asks for a new battery. In eco mode the load runs directly on mains power,
and on some models it can lose power briefly during transfer to battery. The plate turns red when
less than five minutes of runtime are left, whatever the charge gauge claims — and when the agent
carries no charge OID at all, the icon shows "—" and still raises the alarm. A **UPS self-test**
(`onBatteryTest`) is not running on battery: the mains is there and the battery carries the load
by design, so no red plate, no Error event and no "mains restored" follow it. The threshold dialog
for such metrics asks for and shows **charge**, not the internal severity. A laptop battery's
charge thresholds only apply while it is discharging: on the mains there is no highlight. On the
*known* mains, that is — when Windows answers "power state unknown", the charge thresholds do
apply and the tooltip says so, because a green plate over a state nobody measured is the same
mistake the UPS `unknown` status is kept apart from.

**What a stopped fan means is a choice** ("При остановке"): any standstill is an alarm (the
default), a legitimate zero-rpm mode is allowed (red only when the fan stands still while its
duty cycle is being driven), or watch without alarming. A duty cycle is not proof of rotation, so
a GPU fan whose driver reports no rpm raises no standstill alarm at all, and says so.

**Transitions into the red raise a notification and are written to the Windows Application
log** (source TrayMon) — by default for disks, RAID disks, fans, free space and the UPS. A balloon
needs somebody in front of the screen; a server's existing monitoring reads the event log without
one. It can be switched on or off per icon, and **the UPS going onto battery now obeys that same
checkbox** — it used to take a path of its own and ignore it. On the UPS the same checkbox also
raises **warnings** (Warning in the log) when it enters or leaves a bypass and when it starts or
stops asking for a new battery: yellow states, but the ones that decide whether the next outage is
survived, on an icon hidden by default. AVR and eco mode appear on the plate and in its tooltip.
A state already present at startup is reported too: a RAID disk already failing, a
volume already full, a UPS already on battery. The last 50 colour changes are listed in the
diagnostics window. Event 1000 keeps stable message markers for filters: `[start]`, `[stop]`,
`[critical]`, `[source-lost]`, `[source-returned]` and `[ups-state]`.

**A source can be marked as expected** ("Источник обязателен"): losing and regaining its data is
then an event of its own — a balloon and a log entry **whatever the notification checkbox says**,
since that one is about the red, is off by default on most metrics and does not exist on volumes
and uptime — and the summary icon counts such gaps. An expected source absent from the start (an
agent that never answered, a volume not plugged in) gets a grey icon with its reason instead of
being nowhere. Everything is optional by default — a fresh machine must not raise an alarm for
every technology it does not have.

The first reading is not a recovery. After a day without a reading, an expected source
releases its tray position but keeps its loss history and `dead` rows for this session.
Expected free-space sources get unassigned positions first. Expected sources without an
icon are named in the summary and still contribute to alarms. After sleep, the summary
keeps outstanding alerts marked as pending until a new reading or timeout.

Each condition has its own hysteresis. An unknown UPS mode cannot confirm mains recovery.
Missing runtime does not clear a low-runtime alarm. Minutes and seconds distinguish readings
near the five-minute boundary. A partial reply keeps the dated SMART verdict for an identified
RAID disk and outstanding wear or spare warnings for an NVMe drive with a unique serial.
Losing a working GPU tachometer turns its icon grey. Duty alone is used only if RPM was never available.
Unknown network bandwidth leaves traffic visible, CSV severity blank and the source unranked.
Resuming the calculation does not duplicate the original alarm.

**Nobody sees balloons while the session is locked or disconnected.** On coming back, if anything
went into the red or an expected source went quiet meanwhile, the program says once how many, and
how many are red now. The count covers the whole absence. Expected-source losses and returns
and events with notifications enabled are written to the Windows Application log.

**Alarms are not encoded in colour alone.** A yellow plate grows a triangular notch in its
top-right corner, a red one gets two, top and bottom. Colour cannot be told apart under
deuteranopia or on a bad panel; shape can. The notches follow the state, not the plate's RGB:
picking the warning colour by hand used to give a healthy metric the alarm shape.

## Settings

Right-click any icon. The root menu holds the frequent things — "Настроить этот значок ▸"
(appearance, rename, thresholds, a gigabytes-left threshold for free space,
the standstill policy for fans, threshold alarms on/off, notify on red, mark as expected), hide this
icon, the full list of icons grouped and in a stable order, a summary window (also on left click;
on the summary icon it is ordered by severity), "poll now" — and everything about the installation
lives in "Программа ▸": start with Windows, desktop shortcut, open and re-read the settings file,
diagnostics, about, uninstall. Then "Выход".

In the icon list, select a row and click **Настроить выбранный…** or press Shift+F10, the Menu key
or Ctrl+Enter. Right-clicking a row opens the same settings. In the summary, **По группам** groups
the readings and **По остроте состояния** puts the most urgent ones first.

Traffic on a link with unknown bandwidth keeps the adapter's colour. Its load percentage is unavailable.
A required adapter still reports loss and recovery. A missing required device keeps its place in
the summary even if every tray position is already assigned.

Thresholds are not offered where there is nothing to set: fans alarm only on standing still,
volumes and uptime never alarm at all, and the summary icon's colour is the worst plate's. Switching
threshold alarms off keeps the configured limits and notification preferences, and suspends
the alarm colour, threshold messages and contribution to the summary. Expected-source events
and UPS state changes remain independent. The battery checkbox retains its setting on mains.
Enabling notifications for both the summary and the same source produces one message. "Poll now" also rediscovers the disks
behind the controller and restores SNMP OIDs the agent once refused. The diagnostics window also
shows what the program's own cycles went to, by source and drawing, as shares — a hint where to
look. Use a [paired measurement](measuring.md) to compare builds.

Click the summary icon for a list of alarms, missing expected sources and full details,
including release limits for held alarms. F5 or **Обновить** refreshes a timestamped summary
or diagnostics snapshot from existing readings. Diagnostics distinguishes attempts from successful
responses, lists current and last successful CSV destinations and offers **Проверить уведомление**
to send a test balloon without recording an alarm. **Опросить фоновые датчики сейчас** requests CPU
temperature, fans, disks, RAID, UPS, space and eligible I/O processes. Results appear on the next
tick after each reply. CPU load, RAM, GPU and network stay on schedule.

**"Оформление…"** groups the background, automatic/light/dark digits, and the window/menu theme.
It previews the real 16/24/32 px renderer in all four states with contrast ratios. Automatic digits
choose the stronger sRGB contrast. Cancel discards the draft; Defaults resets only background and ink
when Apply is pressed, preserving thresholds, captions and GUIDs. Windows high contrast takes priority.
Native combo boxes, window title bars, colour and message dialogs keep their system appearance.

In the icon list, right-click, the menu key, Shift+F10 or Ctrl+Enter opens the selected source's
settings without making it visible. The tooltip includes its value, unit, state and device id;
ordinary checkboxes still keep the list open. The root menu names the value, unit and state.

Diagnostics offers **"Копировать полностью"** for the full local text and **"Копировать для отчёта…"**
for a preview built from the current snapshot. The preview has a separate copy button and neutral
metric names; captions, paths, serials, account names and arbitrary error text are omitted. No sensors
are polled again. Copy success or failure appears in the same window.

**Threshold highlighting overrides the chosen plate colour.** While a value is above the warning
threshold the icon is yellow or red whatever colour was picked; the appearance preview explains this.

**The first run shows three to five icons** — CPU, RAM and the summary icon, plus GPU and VRAM of
the first card on a machine with an NVIDIA card. The rest are switched on from the menu: seventeen
icons at once would go straight into the Windows 11 overflow, and the menu lives on the icons. **The
summary icon stands for all the hidden ones:** it turns yellow and red with them, so a UPS asking
for a new battery or a disk at 60 °C shows in the tray while their own icons are off.

**While the session is locked or RDP is disconnected, the common tick slows from 2 s to 30 s.**
Source periods stay in milliseconds, but starts and application of results are quantised by the
current tick. With default settings UPS reads start every 30 s and RAID reads every ten minutes;
the result may wait another tick. Windows logging remains active. Returning refreshes overdue sources.

Everything is written to `TrayMon.json` next to the executable:

```json
{
  "TickMs": 2000,
  "Icons": {
    "cpu":  { "Enabled": true, "Color": "#1C5CA8" },
    "ram":  { "Enabled": true, "Color": "#408080", "Warn": 88, "Crit": 95 },
    "gpu.8f3a1c27": { "Enabled": true, "Color": "#E8E8E8", "Ink": "dark" },
    "fan.Nuvoton NCT6796D/Fan #1": { "Enabled": true, "Label": "CPU fan", "Alerts": false },
    "fan.Nuvoton NCT6796D/Fan #3": { "Enabled": true, "Stall": "zero-ok" },
    "free.C:": { "Enabled": true, "WarnGb": 40, "CritGb": 10 },
    "ups":  { "Enabled": true, "Required": true }
  },
  "Ups":     { "Host": "127.0.0.1", "Port": 161, "Community": "public", "TimeoutMs": 1500 },
  "Net":     { "NotPhysical": ["Loopback", "isatap", "Teredo", "vEthernet", "Virtual",
                               "Pseudo", "Npcap", "WAN Miniport", "Bluetooth", "QoS", "Filter"],
               "Include": ["vEthernet (LAN)"],
               "Bandwidth": { "Wi-Fi": 1200 } },
  "Tools":   { "Smartctl": "C:\\Program Files\\smartmontools\\bin\\smartctl.exe",
               "SmartctlScan": "--scan-open -d csmi" },
  "Sensors": { "UseSensorDriver": true },
  "Log":     { "Enabled": false, "EverySeconds": 60, "MaxMb": 32, "Path": "" },
  "Slots":   { "net": { "Realtek Gaming 2.5GbE Family Controller": "6f2a1c40-…-7c9e5b000008" } }
}
```

Icon ids: `cpu`, `ram`, `cpu.temp`, `gpu.<card key>`, `vram.<card key>`, `gpu.temp.<card key>`,
`fan.gpu.<card key>`, `disk.<model>@<serial>`, `disk.raid.<serial>` — or `disk.raid.@port/<type>/<device>` with escaped components when there is no serial —
`fan.<chip>/<sensor name>`, `net.<adapter description>`, `vol.<drive letter>`,
`free.<drive letter>`, `ups`, `battery`, `uptime`, `worst`.

Direct-disk serials are uppercased. Removing another drive cannot change an identified drive's
settings or GUID. Legacy model-only and `#2` entries stay in JSON: they contain no serial proving
ownership and are never assigned automatically. Select their appearance/thresholds again or transfer
an entry manually after verifying its serial. Diagnostics counts legacy entries; their required flag
cannot reserve an identified disk's GUID. Missing or duplicate serials use `<model>@unknown#N`;
their identity across changes in disk membership is not guaranteed, and they do not share identified keys.

**A card key is the last eight characters of its NVML UUID**, not its index: the index moved when
a card was added, removed or swapped, and the settings then belonged to a different card. A fan key
always includes the chip — it used to be the bare name while that name was unique, and flipped
back and forth as a second SuperIO chip appeared and went. Older ids (`gpu.0`, `fan.Fan #1`) are
carried over automatically on the first run of this version.

Use **Копировать локальный ключ TrayMon.json** in the icon menu to get the exact RAID
key. Diagnostics lists unmatched numeric keys from older versions. They are never reassigned by index.
Opening settings from the menu creates the initial file with current visibility. Reload before
that leaves the initial choices intact. Threshold changes immediately update the summary and CSV.

Per-icon fields: `Enabled`, `Color`, `Label`, `Ink`, `Warn`, `Crit`, `Alerts`, `NotifyOnCritical`,
`Required`, `Stall` (`zero-ok` or `off`), `WarnGb` / `CritGb` (free space only). `Alerts: false`
disables threshold alarms and preserves the limits. Unusable values are dropped
and reported in the diagnostics window: a number outside 0…10⁶ (an overflowing `1e400` included),
a red threshold on the wrong side of the yellow one — and a lone `Warn` or `Crit` that makes such
a pair together with the built-in threshold (`"Crit": 50` on a RAID disk, whose built-in yellow is
55, switched the alarm off altogether, a failing disk included). Such values used to load in
silence. That is a **note, not a refusal to read the file** — everything else in it still applies,
and the "could not be read" dialog is reserved for a file that really did not parse. `NaN` and
`Infinity`, as a literal or a string, are that: the JSON reader refuses them outright.

A disk that reports its own temperature limits (NVMe WCTEMP/CCTEMP) is judged by them instead of
the built-in 60/70 °C — an NVMe drive under load runs at 60–70 as a matter of course. The tooltip
shows them, "Пороги…" offers them as current, and your own `Warn`/`Crit` still win.
The disk menu can clear just this pair to follow hardware limits again, with built-in limits
as fallback. Both threshold fields accept a point or comma in the UI. JSON uses a point.
The UI and diagnostics warn about thresholds above 100% for bounded percentages such as CPU
load. This excludes temperatures and relative network load. Diagnostics also shows effective
values for rejected intervals, UPS port and timeout, and log size.

The file is written in UTF-8 with Cyrillic as itself: a caption typed into "Переименовать…" used to
land in it as `Пр…`.

**Files from older versions are migrated, not rejected.** Before `Alerts` existed, a switched-off
highlight was written as `"Warn": 1000000000, "Crit": 1000000000`, and such files are still around.
That pair is an instruction, not junk: it is read as `"Alerts": false` and the file is rewritten in
the current spelling on the next save. Dropping it would switch the highlight back on for icons
somebody had deliberately silenced.

- `TickMs` — the common tick interval (2000–60000 ms), used both to start readers and apply results.
  Source periods remain separate, but starts round up to a tick: a 62 s period becomes about 120 s
  at a 60 s tick. A completed background snapshot may wait another tick before being applied.
  Detection latency includes the source period, start quantisation, reading duration and application
  delay; there is no one-tick upper bound. Freshness is 2 × max(source period, current tick) + 30 s.
- `Theme` — `light`, `dark` or `null` (system colours), shared by windows and menus. Windows high
  contrast takes priority; native colour and message dialogs use the system theme.
- `Net.NotPhysical` — **a custom list replaces the built-in one entirely**, which is why it is
  spelled out in full above. See [`NetSettings.BuiltInNotPhysical`](../shared/Config.cs) for the defaults.
  An empty list restores the built-in filters. An empty `Net.Include`
  clears the exceptions. Blank entries are discarded. `Net.Include` is the way to keep a VPN
  or a virtual adapter you do watch without rewriting that list; `Net.Bandwidth` gives the percentage a figure to divide by
  where the driver leaves `Current Bandwidth` empty or where a Wi-Fi link rate is not a capacity;
  of several substrings matching one adapter, the longest wins. With no link speed the utilisation is not invented: there is no threshold colour and the tooltip
  says the link speed is unknown. A configured bandwidth does not stand in for the link itself: a
  Wi-Fi out of range or an unplugged cable still greys the icon out with "no link".
- `Tools.Smartctl` — a relative path is resolved against the program folder, never against the
  working directory. It is refused only in the case where refusing buys something: **the program
  folder is protected and the configured tool is somewhere weaker** — a settings file leading an
  elevated process out of a safe folder. When the program folder itself is writable by a
  non-administrator, smartctl runs as usual and the diagnostics window says so: TrayMonN.exe and
  its DLLs sitting beside it can be replaced just as easily, so blocking one tool would change
  nothing about the risk while silently costing the RAID temperatures.
- `Tools.SmartctlScan` — a scan and nothing else: `--scan` or `--scan-open` with `-d TYPE`
  (`-d megaraid,N`, `-d aacraid,...` for LSI and Adaptec). It goes onto the command line of an
  elevated process, so anything else is dropped — CSMI applies, with a note in «Диагностика…»
  and `--once`. The corrected scan is persisted on the next settings save.
- `Sensors.UseSensorDriver` — `false` keeps LibreHardwareMonitor, and the WinRing0 driver it
  loads, unopened. CPU temperature, motherboard fans and NVMe wear then have no source and say so.
- `Log` — `time;id;value;unit;severity;status;measured_at;level`, one row per source with a confirmed
  reading or state, including the summary. Values use fixed units. GPU duty uses `duty.fan.gpu.*`,
  and RPM uses `fan.gpu.*`. IDs are quoted and timestamps have a UTC offset. `ok` means a fresh
  state was accepted on this tick, including a cached snapshot. Use `measured_at` to identify new
  measurements. `dead` means the source went away, and value and
  severity empty, `measured_at` its last measurement (such rows used to simply stop); or `stale` —
  the previous value, while a background poll has not answered yet after the machine slept.
  `level` includes hysteresis. Values −2, −1, 0, 1 and 2 mean unknown, missing, normal, warning
  and critical respectively. On a header change the old file moves to the first unused name
  among `.old`, `.old.1`, `.old.2` and so on.
  The shortest logging interval is 30 seconds. Before the file exceeds `MaxMb`, TrayMon moves it
  to `.1`. If a reader blocks replacement of `.1`, the full file goes to the first free `.old`
  or `.old.N` name. These extra copies remain on disk. Diagnostics counts failed and refused
  batches. Writes run on a
  background thread, because on a network share it used to block the whole poll. The rule
  `smartctl.exe` follows applies here too: **with the program folder protected and the log sent to a
  folder an ordinary user can write to**, it is not written — an elevated process appends to and
  renames that file, and a junction put in its folder would send both anywhere.
- `Slots` — which tray identity each source holds. Written by the program: without it, a restart
  with one device absent handed its GUID, its tray position and its visibility to the next device.
- `Ups.Community` — `public` is rarely the right answer; set your own.

For editor hints, add `"$schema": "./TrayMon.schema.json"` to the JSON object. The schema
ships next to the executable.

Use a full path or a path relative to the program folder for `Tools.Smartctl` and `Log.Path`.
A drive without a root separator or a root separator without a drive is ambiguous and prevents loading.
An invalid `Theme`, `Ink`, `Stall` or `Color` falls back to its default and appears in diagnostics.
Use exactly six hexadecimal digits after `#` for the colour.

TrayMonN picks up an edit on the first poll after the file stops changing. TrayMonR waits one second
after the last file notification. **Перечитать настройки** reloads immediately.
The UPS address, the smartctl path, the adapter filter, `TickMs` and the sensor
profile only take effect on restart. A change from the menu rewrites the file whole — but re-reads
it first when it was edited from outside, and carries only the one setting being changed onto the
fresh copy, not the icon's whole entry. Auto-reload never moves an unreadable file aside: `.bad` is
only made at startup, and an existing `.bad` is kept. **A file that failed to load at startup and
stayed in place** (a `.bad` already existed) is never overwritten with the defaults, by the scheduled
save or by the menu: it has to read first — and then its settings and its whole `Slots` history come
back, with whatever was handed out on the defaults meanwhile only added to it. Concurrent edits
are checked by content. Versions that cannot be merged automatically remain in
`TrayMon.json.*.conflict` or `*.rollback`.

You cannot hide every icon, from the menu or through the file: the menu lives on them, and
without the last one there would be no way even to quit.

## Where the data comes from

| Metric | Source | Period | Cost |
|---|---|---|---|
| CPU load | PDH: `\Hyper-V Hypervisor Logical Processor(_Total)` or `\Processor Information(_Total)` | 2 s | 3 ms |
| RAM and commit charge | `GlobalMemoryStatusEx` | 2 s | 1 ms |
| Laptop battery | `GetSystemPowerStatus` | 2 s | &lt; 0.1 ms |
| Uptime | `GetTickCount64` | 2 s | 0 ms |
| GPU load, memory, temperature, fan | `nvml.dll` (P/Invoke), every card | 4 s | 4 ms per card |
| CPU temperature, fans | LibreHardwareMonitorLib, on a pool thread at normal priority | 6 s | 20–45 ms |
| Network per adapter, volume throughput | PDH wildcards in a query of their own — an average over the 6 s | 6 s | 6 ms |
| Heaviest I/O processes | PDH: `\Process(*)\IO Data Bytes/sec`, background, only with a volume icon shown | 12 s | 12 ms |
| Disk temperatures | `IOCTL_STORAGE_QUERY_PROPERTY`, background | 62 s | &lt; 1 ms per disk |
| NVMe wear and spare | LibreHardwareMonitorLib, SMART, background — NVMe and disks the driver did not answer for only | 62 s | 6 ms |
| Free space | `GetDiskFreeSpaceEx`, background | 300 s | 2 ms |
| Temperature and health of disks behind RAID | `smartctl.exe`, background | 600 s | ~90 ms per disk |
| UPS charge, runtime, load | SNMP, PowerNet MIB, hand-rolled over UDP, background | 30 s | 17 ms |

Anything costing more than a few milliseconds is read in a `Task.Run` behind a flag that stops
a slow answer from overlapping the next one, and those pool threads run in background mode, so
they compete with the real work of the machine for neither CPU nor I/O — except the CPU
temperature and fan read. The sensor library moves its thread from core to core, and a
background-mode thread waited on every busy core for the scheduler's anti-starvation boost: under
full load, exactly when the temperature matters, one read could outlast its freshness limit. The
work, and so its CPU time, is the same either way.

**Network and volumes are collected in their own PDH query, and only when read** — every 6 s. A
rate counter is the difference of the last two collects; sharing the CPU query, they were collected
every tick and read every third, so the icon, the five-minute line, the CSV and the bandwidth
thresholds saw the last two seconds of every six. The value is now the average over all six, which
smooths a short burst. Measured per collect: CPU alone 0.04 M cycles, network and volumes 2.6 M,
all six together 2.8 M — six seconds of collects now cost 2.7 M cycles instead of 8.4 M.

**The periods above are wall-clock, not multiples of the tick.** While they were multiples, a
`TickMs` of 30000 — or a locked session — turned the UPS's "30 s" into 450 and the RAID "600 s"
into two and a half hours, taking the event-log entries with them. A source is now polled on the
first tick after its deadline.

A rule used to be documented here: "if two periods share a divisor, their phases must differ
modulo it". It was wrong — a collision happens exactly when the phases agree modulo the *gcd* —
and its own table broke it, since 31 and 3 are coprime. What actually matters is not arithmetic:
no heavy read happens on the UI thread at all, the CPU and board part of the sensor library cannot
be entered from two threads (its own lock; the drives have a separate one), and a slow answer
cannot pile up on the next one (the running flags). Two background polls overlapping is allowed
and costs the UI thread nothing.

A source that is not there — the SNMP agent defaults to the loopback, `smartctl.exe` may never
have been copied — is polled every five minutes instead of every thirty seconds after five
failures in a row. That only acts on the UPS: the RAID disks are polled every ten minutes anyway,
longer than the back-off. "Опросить фоновые датчики сейчас" (poll now) resets it immediately.

Uptime used to be `\System\System Up Time` and cost 5.7 ms per tick against 1.8, because one
collect gathers **every** object the query mentions and the `System` object carries the process
and thread counters. `GetTickCount64` answers the same question for nothing. The lesson stands —
look at the counter's object, not at the counter — and `\Process(*)` is the live illustration:
it really is needed, and it lives in a query of its own on a slow schedule.

Four decisions this was written for:

**CPU is read from the hypervisor counter when there is one.** On a Hyper-V host
`\Processor Information` only sees the root partition: it read 13 % while the hardware was
actually 65 % busy.

**The GPU goes through NVML, not through the sensor library.** One GPU update in
LibreHardwareMonitor costs 68 ms against 4 ms in NVML, so `IsGpuEnabled = false` is assigned
explicitly, with a comment, rather than left to the default.
If one of several cards disappears, TrayMonN retries discovery. Once the remaining cards
respond consistently, it checks the device count once a minute for a returning card.

**Disk temperature comes from the storage driver, not from the sensor driver.**
`IOCTL_STORAGE_QUERY_PROPERTY` with `StorageDeviceTemperatureProperty` (52, not 77 — one version
had the wrong id here and the query failed on every driver) asks the same question through the
ordinary storage stack: no kernel driver and **no elevation** — the device is opened with zero
desired access, which is all a property query needs. NVMe wear and spare are an NVMe log page and
still come from the sensor library, matched up by model — but only unambiguously: where two disks
fit one description, neither is given a wear figure. Disks only the library can see do not vanish
from the list when the driver answers for others. Without elevation the wear figures are simply
absent while the temperatures remain. **The library is asked only about NVMe drives (for the wear)
and drives the driver did not answer for:** a SMART read of every drive every minute was thrown
away for SATA, which has neither wear nor spare, and a SMART command is what spins a parked hard
disk up. The drives are read under a lock of their own, apart from the CPU and the board, so a
query hanging on a dying disk or a USB bridge no longer greys out the CPU temperature and the fans,
and exiting waits for it three seconds at most.

**Disks behind a RAID controller** are exposed by no Windows API — an array is one device to
the system. `smartctl` from [smartmontools](https://www.smartmontools.org/) reaches them over
CSMI (configurable: LSI and Adaptec need a different `-d`). Its **JSON** output is parsed rather
than its human-readable table: Samsung and some Intel SATA SSDs report temperature in attribute
190 rather than 194, NVMe and SCSI answers have no attribute table at all, and a row saying
`FAILING_NOW` broke the pattern exactly as the disk started to fail. Sleeping drives are not
woken (`-n standby,0`), and do not lose their icon: smartctl stops at the power check before
reading even the model, so a sleeping disk is shown alive, with the name and health of its last
answer and a tooltip saying it is asleep. A disk already asleep when TrayMonN started has no name
to show yet: its icon appears once it wakes, and until then "Диагностика…" and `--once` say how
many devices are asleep unidentified. Devices are deduplicated by serial number and the device list is
rediscovered hourly and on "poll now" — one healthy old disk used to hold the old list for ever.
The same query brings back the SMART health verdict: a failing disk matters more than a warm one,
so a disk **with no temperature but a bad verdict** gets an icon too. It used to be dropped from
the list before its health was even looked at. A healthy disk without a temperature gauge stays
alive too: its icon shows "—" and the tooltip explains why, alongside its health. Rediscovery
forgets identities cached for missing ports, so a sleeping disk on a returning port cannot inherit
the previous disk's name.

**The UPS is asked over SNMP rather than Windows.** An old Smart-UPS on RS-232 is invisible
to the system — no `Win32_Battery`, no battery-class device. Only the service holding the COM
port has the readings, and it can republish them over SNMP. Note that APC NMC firmware 6.x and
later, and PowerChute Business Edition 10 and later, ship with **SNMPv1 disabled** — it has to
be enabled on the card. A five-OID GET is all-or-nothing, so an agent missing one of them
answers `noSuchName` and returns nothing at all; the program reads the error index, drops the
named OID and retries, remembering the working set. Even if only one OID is supported, it is read
in the same poll (at most five requests). **Only `noSuchName` drops a varbind** — any
other error is the agent having a bad moment, and treating those the same way could cost the charge
or the power status for the rest of the session. "Poll now" asks for the full set again. Accepted
numbers are range-checked: a charge of −1 or 200 is not a charge.

The reply is treated as hostile input: Windows has no privileged ports, so any process can
occupy `127.0.0.1:161` while the real service is stopped. It is worth being precise about what
that buys. Such a process receives the request itself, community and request id included, so
checking the PDU type, the id and the community keeps out *other* datagrams — stale replies and
stray traffic — not a squatter. Against a squatter the defence is that there is nothing to
attack: every length is bounded by the packet, the parser cannot be hung or crashed, and the
worst a forgery can do is lie about the battery.

## Icon order

Every icon registers through `Shell_NotifyIcon` with its own `guidItem` rather than through
WinForms `NotifyIcon`. Without a GUID the Windows 11 tray treats every icon of a process as
one group and drags them together. With one, each icon keeps the place the user put it.

A metric always gets the same GUID, and families that come in numbers (adapters, volumes,
disks, fans, cards) take one from their own pool keyed by the name of the source — never by
position in a list, which used to move the moment a USB stick added a drive letter. **The
assignment is remembered in `TrayMon.json`** (`Slots`): the table used to be rebuilt at every
start in the order sources first answered, so a restart without device A gave A's GUID, its tray
position and its visibility to device B. A slot is released only after its source has been silent
for a day (sleep not counted) — and never if it is the last icon the menu lives on. With no free
slot left, a newcomer takes the slot of a device that is absent, and the absent one's record goes:
one GUID never has two owners, and the section does not grow with devices that came and went
between runs.

If the shell refuses an icon with a GUID — usually because of an entry left over from an
earlier location of the executable — the program removes the stale entry and retries, and after
several refusals in a row falls back to registering by window handle. Icons then group together
again and lose their positions; they keep working. `ERROR_TIMEOUT` is handled separately: the
shell was merely busy and the icon may even have been added, so it is not deleted — the program
tries `NIM_MODIFY` and retries later. Without that, two timeouts during logon, which is exactly
when `explorer.exe` is busiest, cost the icons their GUIDs for the whole session.

**Two copies must not run at once, and the program prevents it.** A GUID belongs to the icon,
and is exclusive to that icon. A second launch offers to open the existing instance's
summary in the same Windows session, then exits.

**Do not change or renumber the GUIDs in [`Program.cs`](../TrayMonN/Program.cs).** Windows keeps the icon's position
against the pair "path to exe + GUID". A restart of `explorer.exe` is handled: the shell
broadcasts `TaskbarCreated` and the icons register again.

## Installing

Use the offline installer or the portable package containing the executable and its libraries.

**Put it in `%ProgramFiles%\TrayMonN`, not in a profile folder.** Autostart is a scheduled
task running elevated with no UAC prompt, so a folder an ordinary user can write to would
mean any process of that user could replace the executable and inherit those rights. The
program checks the folder permissions **and those of every folder above it**. The `Delete`
permission on a parent folder allows it to be renamed with the protected installation inside.
The check includes inheritable permissions on future files, the executable, neighbouring DLLs,
runtime and provider files, `TrayMon.json` and the configured or bundled `smartctl.exe`.
An update or uninstall leaves foreign and modified tasks in place. Reinstallation accepts saved
settings, conflict backups and rotated copies of the default CSV log.
**The same goes for where a path really leads:** a
junction or a symbolic link in it (`D:\Apps` → `E:\Shared\tools`) used to be checked by the path as
written, and the real folder by nobody; a path that cannot be resolved counts as unchecked. The task is refused when write access is open to
anyone but administrators — **and when the permissions could not be read at all**, because a check
that silently did not run must not look like one that passed. The folder's owner (who can grant
themselves anything, holding no explicit permission) is reported in the diagnostics window but
does not block anything: on a normally installed machine that owner is the administrator who
created the folder. The same window lists the program's files owned by anyone but Administrators,
SYSTEM or TrustedInstaller — what a move instead of a copy, or a manual change of owner, leaves
behind. That too is a line to read, not a refusal.

Running the assembly through the runtime (`dotnet out\TrayMonN\portable\TrayMonN.dll`) is a way to see the
unelevated behaviour, not an installation: `Environment.ProcessPath` is then dotnet.exe. With no
`TrayMonN.exe` beside the assembly the install actions refuse instead of registering a task for
dotnet.exe without its argument.

Optional alongside it: `smartctl.exe` and `drivedb.h` from smartmontools, for disks behind a
RAID controller.

## Requirements

- Windows 10 / 11 / Server 2016+ (x64)
- The portable build requires [.NET 8 Desktop Runtime](https://dotnet.microsoft.com/download/dotnet/8.0) x64
  or a compatible later version. The offline installer includes its own runtime.
- **Administrator rights** for three things: the CPU temperature and NVMe wear come from a
  kernel sensor driver, the autostart task is created with `HighestAvailable`, and the settings
  file is opened in Notepad from `%ProgramFiles%`. Everything else works without elevation,
  disk temperatures included
- optional: `smartctl.exe`, an NVIDIA driver, a UPS with an SNMP agent

## Building and checking

```powershell
dotnet publish TrayMonN/TrayMonN.csproj -c Release -o out/TrayMonN/portable
out\TrayMonN\portable\TrayMonN.exe --once            # from an ELEVATED console
out\TrayMonN\portable\TrayMonN.exe --once --icons    # plus one tick of the icon layer
dotnet test tests/TrayMon.Tests/TrayMon.Tests.csproj --blame-hang --blame-hang-timeout 30s
```

The manifest asks for `requireAdministrator`, so `--once` will not start from an ordinary
console (`ERROR_ELEVATION_REQUIRED`). To see the unelevated behaviour, run the build through
the runtime instead: `dotnet out\TrayMonN\portable\TrayMonN.dll --once`. Unelevated, the `sensor driver` line reads
`loaded, but reads no temperatures without an elevated token` — the library opens without
elevation and reads nothing; `UNAVAILABLE` means it did not open at all, and says why.

The code that never touches a driver is covered by tests — the hand-rolled SNMP parser, the GUID
pool and its persistence, the alert level with its hysteresis, the time-based statistics window,
the summary scale, the number formatters, the storage-temperature descriptor, the redactor, CSV
quoting and the settings round-trip against a hostile file. The git secret-guard hooks have their
own regressions in `tools/Test-GitHooks.sh`, driven by a real `git commit -m` in a temporary
repository — the only way one of their bugs was visible at all. Everything else is hardware,
drivers and the Windows shell, and `--once` is
the smoke test for that part: it prints every value with the cost of each source in
milliseconds, **twice**, cold and warm. The cold call — PDH buffers unallocated, instance lists
not warmed — is not a steady-state measurement and two builds cannot be compared by it; the
warm one is a first approximation of the steady state, though it still does not include the
price of the icons.

`--once --report` prints only the anonymized snapshot used by the public-report preview after one tick.

`--once --icons` additionally runs a real tick of the icon layer without registering anything
in the tray. Transitions and final rows share the GUID suffix, neutral metric and source number.
An expected source with no tray position shows `--` in place of the suffix.
`--ticks N` runs several ticks with real spacing, so
fading, a source coming back to life and non-garbage rate counters are visible. A non-zero exit
code means the icon layer threw somewhere — the report used to print and return success. The tick
is dearer here than in the running program on purpose: the background reads happen *inside* it, so
that the dry run exercises the same publication path rather than one of its own. Redraws and calls
into the shell are always
zero in that mode — the tray is not touched at all — and the report says so, because 0/0 there
looks exactly like the broken registration those counters exist to catch. Read them in the
diagnostics window of a running program, where about 1.5 calls per tick across the whole tray
is normal.

`--once` output replaces known absolute paths, the SNMP address and disk serials; `--icons` omits
custom captions and free-form slot details, reporting neutral names, GUID suffixes, values, units,
levels and snapshot ages. People paste it into public issue trackers. The full picture is in
the "Диагностика…" (diagnostics) menu item, which stays on the machine.

## Uninstalling

The **"Удалить регистрацию…"** menu item lists what will go, offers a checkbox for `TrayMon.json` and
two buttons named after the action. (It used to be Yes / No / Cancel, where "No" also uninstalled
— it only meant "keep TrayMon.json".) Only our own things are removed: the scheduled task if it
starts **this** copy, the desktop shortcut if it points at it, and the tray positions keyed by
"path to exe + GUID". Anything belonging to another installation is left alone and the report says
so. Unreadable shortcuts stay in place. After exit, check the folder and copy any settings, CSV logs
and backups you want to keep elsewhere before removing program files. The report lists the paths.
Deleting the executable alone is not enough
— the task would remain, launching a file that no longer exists at every logon.

The autostart checkbox reflects what the scheduler actually holds: the task must be enabled, carry
an enabled logon trigger, belong to this account and start this file. A task with no action, a
disabled one or somebody else's does not tick it, and the item's tooltip says which. The task name
is shared by every installation. The menu asks for confirmation before replacing another copy's
task. If the final check finds a different command for that task, open the menu again to review it.

**Watching only starts at logon** — the task fires on it, so after an unattended reboot nothing runs
until somebody logs in. That is why TrayMonN writes Information events "запущен" (started, with the
version and the number of icons on) and "остановлен" (stopped, the end of a session included) to the
Application log: external monitoring can alarm on "no start event after the boot", which silence
alone cannot tell apart from "all is well". The start event also tries the channel at once.

Tray positions live in `HKCU\Control Panel\NotifyIconSettings`, which is a **Windows 11**
mechanism; Windows 10 and Server 2019–2022 keep the same state in an undocumented binary blob
inside `TrayNotify\IconStreams`, which the program does not touch and says so.

## Moving to another computer

TrayMon detects the hardware at startup. Copy your settings only if the destination needs them.
Keep the `Slots` table to retain assignments for devices with matching keys.

| Missing component | What to expect |
|---|---|
| Hyper-V counter | The regular processor counter is used. |
| NVIDIA driver | GPU load, memory, temperature and fan readings are unavailable. |
| Elevated sensor access | CPU temperature and NVMe wear may be unavailable. Disk temperatures can still work. |
| Laptop battery | The battery icon is omitted. |
| `smartctl.exe` or a supported RAID controller | No disks behind RAID are discovered. |
| UPS agent | A required UPS shows the reason for the missing reading. A previously responding UPS turns grey if replies stop. |

For AMD and Intel processors the reader looks for the package temperature, then Core Max, Tctl or Tdie,
then the hottest CPU sensor. Disks, volumes, fans, adapters and GPUs are discovered automatically.
An optional fan appears after it first spins. The first Super I/O header is labelled as the CPU fan
by convention. Rename it in the menu if the board uses a different connection.

## If icons are missing

1. Open the overflow beside the clock and drag the icons you want onto the taskbar.
2. Launch TrayMon again to open the existing instance's summary. If there is no prompt, check Task Manager.
3. After Explorer restarts, TrayMon registers its icons again. Restart TrayMon if they do not return.
4. Hover over a grey dash to read the reason for the missing value.
5. Open **Программа → Диагностика…** and check the CPU counter, driver, UPS replies, smartctl path
   and available icon positions. TrayMon keeps a final icon available for the menu.

## Limitations

- Windows and x64 only
- Three- and four-digit values are drawn in a smaller font. There are no five-digit ones: the
  unit moves up a step and the caption says so — free space in TB past 1000 GB, the network in
  Gbit/s past 10000 Mbit/s, volume throughput in GB/s past 10000 MB/s. A fourth font size
  accommodates five characters if needed.
- Limits: 4 graphics cards, 4 disks, 4 disks behind RAID, 8 fans, 8 volumes, 8 free-space
  icons, 8 network adapters — one per prepared GUID. Anything beyond that gets no icon, and
  the diagnostics window says so
- The I/O figures in a volume tooltip are across all devices and all kinds of I/O, network
  included — the counter is `IO Data Bytes/sec`. Splitting them by volume needs a kernel trace
  costing 5–10 % of a core, which is the entire budget of this program
- RAID array state itself is not checked — only the temperature and SMART verdict of each disk
- AMD and Intel graphics are not supported: LibreHardwareMonitor costs 68 ms per GPU poll
  against 4 ms, and a hand-written P/Invoke to ADL and IGCL has not been done. AMD *processors*
  are supported on equal terms with Intel
- **The sensor driver is a known risk, and it remains one.** The CPU temperature and NVMe wear
  come from LibreHardwareMonitor 0.9.4, which loads the WinRing0 1.2.0 driver. Microsoft lists
  that driver as vulnerable (CVE-2020-14979: the device is created with no restricting DACL, so
  any process gets MSR, I/O port and physical memory access), so HVCI blocks it on recent
  Windows 11 and Defender may quarantine the file. TrayMonN narrows the device's DACL right after
  the driver loads — the diagnostics window says whether that worked — and reports `BLOCKED`
  when the driver is loaded but reads nothing. Only LibreHardwareMonitor ≥ 0.9.5 with PawnIO
  closes this completely; that is a new installation prerequisite and a measurement of its own,
  so it is not done here. Everything else, disk temperatures included, works without the driver —
  and `"Sensors": {"UseSensorDriver": false}` keeps it unloaded altogether, at the cost of the CPU
  temperature, the motherboard fans and the NVMe wear figures

## Licence

MIT — see [LICENSE](../LICENSE).

Uses [LibreHardwareMonitorLib](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
(MPL 2.0) for temperatures and fans.
