# Карта кода TrayMon

Открой строку нужной функции перед изменением. Первая колонка ведёт к причинам решений и известным ошибкам.
Команды сборки и проверок собраны в [AGENTS.md](../AGENTS.md). Состав комплектов и источники артефактов описаны в [выпуске](release.md).

## Где искать реализацию

| Задача | [TrayMonN](../TrayMonN/) и [общий C#](../shared/) | [TrayMonR](../TrayMonR/src/) |
|---|---|---|
| [Запуск и тик](design-notes.md#тик) | [Program.cs](../TrayMonN/Program.cs) — `Main`, `RunOnce`, `TrayApp`, меню и окна | [main.rs](../TrayMonR/src/main.rs) — аргументы, [app.rs](../TrayMonR/src/app.rs) — сеанс и окна, [engine.rs](../TrayMonR/src/engine.rs) — опрос и диагностика |
| [GUID](design-notes.md#значки-и-guid), [тревоги](design-notes.md#тревоги) и [живость](design-notes.md#живость-слота-и-меню) | Массивы GUID и `IconSlot` в `TrayApp`. [Pure.cs](../shared/Pure.cs) — `GuidPool`, `IGuidStore`, `Stats`, `Alarm`, `Scale`, `Steps`, `Format` | [model.rs](../TrayMonR/src/model.rs) — `Kind::pool`, `Slot`, `Monitor`, `Alarm`. [config.rs](../TrayMonR/src/config.rs) — `GuidPool` |
| [Настройки](design-notes.md#настройки) | [Config.cs](../shared/Config.cs) — чтение и запись `TrayMon.json`, `Slots`, миграции | `config.rs` — разбор, слияние, миграции. [atomic_file.rs](../TrayMonR/src/atomic_file.rs) — блокировка и замена файла |
| [Отрисовка](design-notes.md#отрисовка) | [TrayIcons.cs](../TrayMonN/TrayIcons.cs) — `Shell_NotifyIcon`, [AppearanceDialog.cs](../TrayMonN/AppearanceDialog.cs) — предпросмотр, [WindowTheme.cs](../TrayMonN/WindowTheme.cs) — темы | [tray.rs](../TrayMonR/src/tray.rs), [panel.rs](../TrayMonR/src/panel.rs), [menu.rs](../TrayMonR/src/menu.rs), [theme.rs](../TrayMonR/src/theme.rs) |
| [Системные датчики](design-notes.md#источники-данных) | [PerfSensors.cs](../TrayMonN/PerfSensors.cs) — PDH и uptime. [Sensors.cs](../shared/Sensors.cs) — `Readings`, память, батарея, место, NVML и LibreHardwareMonitor | [perf.rs](../TrayMonR/src/perf.rs) — PDH, [hardware.rs](../TrayMonR/src/hardware.rs) — системные показатели и диски, [gpu.rs](../TrayMonR/src/gpu.rs) — NVML |
| Диски и ИБП | [DiskSensor.cs](../TrayMonN/DiskSensor.cs) и `StorageTemperature` в `Pure.cs`, [HddSensor.cs](../shared/HddSensor.cs) — `smartctl -j`, [UpsSensor.cs](../TrayMonN/UpsSensor.cs) — SNMP и PowerNet MIB | `hardware.rs` и модуль датчиков, [ups.rs](../TrayMonR/src/ups.rs) — SNMP |
| [Отчёты и журналы](design-notes.md#язык-и-публикация) | [Reports.cs](../TrayMonN/Reports.cs), `Redactor` и `Csv` в `Pure.cs`, [WindowsLog.cs](../TrayMonN/WindowsLog.cs) — события Windows | `Redactor` в `engine.rs`, [log.rs](../TrayMonR/src/log.rs) — события и CSV |
| [Права и установка](design-notes.md#процесс-с-админским-токеном) | [Autostart.cs](../shared/Autostart.cs) — ACL, задача и ярлык, [SetupActions.cs](../shared/SetupActions.cs) — `--setup` | [provider.rs](../TrayMonR/src/provider.rs) вызывает [Provider.cs](../TrayMonR/provider/Provider.cs), который использует тот же C# |

TrayMonN и TrayMonR.Provider компилируют `shared/*.cs`. [Product.cs](../shared/Product.cs) выбирает имя по `TRAYMON_R`.
Сам TrayMonR работает и без модуля. [Сравни комплекты](../TrayMonR/README.md#переносимые-комплекты) перед изменением границы процессов.
Проверь совместимость [схемы](../shared/TrayMon.schema.json), ключей и GUID в обеих реализациях.
При смене известного ключа используй `TrayApp.Migrate` → `Config.Rename` в C# и `Config::migrate` в Rust.

## Расписание опроса

Периоды заданы в миллисекундах в `TrayApp` и `Source::period`. В таблице приведены секунды для обычного запуска.
Перед изменением прочти [про свежесть данных](design-notes.md#опрос-и-свежесть-данных) и [методику замеров](measuring.md).

| Источник | C# | Rust | Интервал | Исполнение |
|---|---|---|---|---|
| CPU, память, батарея, uptime | `Tick` | `Core` | каждый тик | UI |
| GPU | `GpuEveryMs` | `Gpu` | 4 с | UI |
| Сеть и тома | `IoEveryMs` | `Io` | 6 с | UI |
| Температура CPU и вентиляторы платы | `SlowEveryMs` | `Slow` | 6 с | фон |
| Процессы по вводу-выводу | `TopIoEveryMs` | `Top` | 12 с | фон при включённом значке тома и суммарной активности томов > 0,5 МБ/с |
| ИБП | `UpsEveryMs` | `Ups` | 30 с | фон |
| Статистика в подсказках TrayMonN | `StatsEveryMs` | — | 30 с | UI |
| Температуры и износ дисков | `DiskEveryMs` | `Disk` | 62 с | фон |
| Свободное место | `SpaceEveryMs` | `Space` | 300 с | фон |
| Диски за RAID | `RaidEveryMs` | `Raid` | 600 с | фон |

В TrayMonN тяжёлые чтения запускает `Spawn`, семьи значков читают снимки из `Readings`.
В TrayMonR `App::tick` вызывает `Engine::run_tick`. Результаты фоновых задач поступают по каналу,
`Monitor::apply` обновляет слоты, `Monitor::finish` проверяет давность показаний перед обновлением трея.
В режиме `--once --icons` фоновые чтения выполняются синхронно в обеих версиях.
