# TrayMon

Монитор для трея Windows 10/11 x64. Один значок показывает одно число. Главный приоритет — низкая нагрузка.
[TrayMonR](TrayMonR/README.md) — Rust/Win32 с дополнительным [модулем .NET](TrayMonR/provider/). [TrayMonN](TrayMonN/README.md) — C#/WinForms.
Перед правкой найди реализацию в [карте кода и опроса](docs/architecture.md) и прочти соответствующий [разбор решений](docs/design-notes.md).

## Сборка и запуск

Команды выполняй в PowerShell из корня. Для TrayMonR нужны Rust stable, Cargo и компоновщик, для кода C# — .NET SDK 8.

| Комплект | Сборка | Запуск из консоли администратора |
|---|---|---|
| Rust без .NET | `.\TrayMonR\Build.ps1` | `.\out\TrayMonR\native\TrayMonR.exe` |
| Rust с модулем | `.\TrayMonR\Build.ps1 -WithProvider` | `.\out\TrayMonR\portable\TrayMonR.exe` |
| .NET | `dotnet publish TrayMonN\TrayMonN.csproj -c Release -o out\TrayMonN\portable` | `.\out\TrayMonN\portable\TrayMonN.exe` |

[Установщики](docs/release.md) (.NET SDK 10, Inno Setup ≥ 6.7.4) — `.\installer\Build.ps1 -Edition TrayMonR` или `.\installer\Build.ps1 -Edition TrayMonN`.
Обе версии делят GUID и мьютекс `Local\TrayMon.SingleInstance`. В сеансе запускай одну копию. `--measure` только для замеров.

## Проверки

Сборка и проверки затронутой версии должны пройти. Для [shared/](shared/) проверь TrayMonN и TrayMonR с Provider. Отдельного линтера C# нет.

```powershell
cargo fmt --manifest-path TrayMonR\Cargo.toml --check
cargo clippy --manifest-path TrayMonR\Cargo.toml --all-targets --locked -- -D warnings
.\TrayMonR\Test.ps1
dotnet test tests\TrayMon.Tests\TrayMon.Tests.csproj --blame-hang --blame-hang-timeout 30s
```

- Rust — `.\TrayMonR\Test.ps1 -Filter hysteresis` выборочно, `.\TrayMonR\Test.ps1 -Full` с Win32 в интерактивном сеансе. Таймаут после сборки — 30 с на процесс.
- Без повышения прав запусти `dotnet out\TrayMonN\portable\TrayMonN.dll --once`. Для Rust выполни
  `cargo build --manifest-path TrayMonR\Cargo.toml --locked` и `.\TrayMonR\target\debug\TrayMonR.exe --once --icons --ticks 3 | Out-String`.
- В консоли администратора проверь оба режима диагностики EXE. Команды для TrayMonN —
  `.\out\TrayMonN\portable\TrayMonN.exe --once` и `.\out\TrayMonN\portable\TrayMonN.exe --once --icons --ticks 3`.
  Ожидается код 0 даже без части оборудования. [Трей, меню, RDP и датчики](docs/design-notes.md#проверка) проверь отдельно и укажи пропуски.
- Изменения датчиков, периодов, отрисовки и регистрации значков требуют [замеров](docs/measuring.md) до и после.
  Сравни тёплые замеры `--once` и нагрузку TrayMon и Проводника. В живом трее проверь `Renders` и `ShellCalls`. В `--once --icons` оба равны нулю.

## Правила изменений

- Не меняй [GUID](docs/design-notes.md#значки-и-guid) в `TrayMonN/Program.cs` и Rust. Позиции выдаёт `GuidPool` по аппаратному ключу.
  Сохраняй `Slots`. При смене ключа переноси настройки известного владельца (`TrayApp.Migrate` → `Config.Rename` в C#). Не скрывай последний значок с меню.
- [Пороговый уровень тревоги](docs/design-notes.md#тревоги) вычисляет только `Alarm.LevelOf` в C# и `Alarm::level_of` в Rust.
  При отказе очисти показание. Слот жив, если есть число или подтверждённое состояние.
- [Настройки](docs/design-notes.md#настройки) сверяй со [схемой](shared/TrayMon.schema.json). `TickMs` допускает 2000–60000 мс.
  Переноси прежние настройки при смене схемы. Не затирай непрочитанный файл, внешние правки и существующий `.bad`.
- Сохраняй [границы доступа](docs/design-notes.md#процесс-с-админским-токеном), `requireAdministrator` и полные пути к программам и DLL.
  Автозапуск разрешён только из защищённой папки после `Autostart.InstallUnsafe`. Нечитаемый ACL означает отказ.
  Чужую задачу не удаляй, заменяй только с подтверждением. Перед изменением драйвера прочти [ограничения WinRing0](docs/guide.ru.md#ограничения).
- Интерфейс и подсказки — по-русски. Имена, комментарии и XML-doc — по-английски. В комментариях объясняй причины решений.
- Изменения значков, настроек, порогов и установки отражай в обзорах [EN](README.md) и [RU](README.ru.md) и руководствах [EN](docs/guide.md) и [RU](docs/guide.ru.md).

## Публикация

- Зеркало GitHub публичное. Не раскрывай внутренние имена, адреса, пути, серийники и секреты.
  Весь `--once`, включая ошибки, проводи через `Redactor`. Для `--icons` и публичного отчёта используй только структурированные поля и нейтральные имена.
- В Git Bash подключи [хуки](.githooks/) один раз на клон командой `bash scripts/enable-guard.sh`. Проверь их через `sh tools/Test-GitHooks.sh`.
- Перед публикацией запусти `.\tools\Check-ReadmeOutput.ps1` на свежей сборке TrayMonN и `git diff --check`.
  Прочти весь diff, исключи [локальные данные и сборки](docs/release.md#перед-публикацией). **Любой `git push` подтверждает человек.**
