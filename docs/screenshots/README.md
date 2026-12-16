# TrayMon screenshots · Скриншоты TrayMon

[English overview](../../README.md) · [Русское описание](../../README.ru.md)

The six screenshots show the Russian interface in dark mode. They capture the window contents of TrayMonR 0.1.1 and TrayMonN 1.4.12 on Windows with simulated sensor readings. Click a thumbnail to open the original PNG.

На шести снимках показан русский интерфейс TrayMonR 0.1.1 и TrayMonN 1.4.12 в тёмной теме. Снято содержимое окон Windows с демонстрационными показаниями датчиков. Нажмите на снимок, чтобы открыть исходный PNG.

## TrayMonR · Rust

| Choose icons · Выбор значков | Alerts first · Сводка по остроте состояния |
| --- | --- |
| [![TrayMonR icon picker / Выбор значков](traymonr-picker.png)](traymonr-picker.png) | [![TrayMonR summary / Сводка по тревогам](traymonr-summary.png)](traymonr-summary.png) |

Right-click any icon and choose **Показывать значки…** to select the readings shown next to the clock. Click the summary icon to see the highest alerts first. The example shows a nearly full volume and a GPU temperature warning. The summary score of 103 indicates a critical alert. Its scale puts the warning threshold at 78 and the critical threshold at 100 for every metric.

Щёлкните правой кнопкой по значку и выберите **Показывать значки…**. Отметьте нужные показатели. Щелчок по сводному значку откроет список по остроте состояния. В примере на диске заканчивается место и нагрелась видеокарта. Сводная оценка 103 означает критическое состояние. На общей шкале порог предупреждения для каждого датчика равен 78, критический порог — 100.

## TrayMonN · .NET

| Appearance · Оформление | Report preview · Предпросмотр отчёта |
| --- | --- |
| [![TrayMonN color and contrast preview / Предпросмотр цветов и контраста](traymonn-appearance.png)](traymonn-appearance.png) | [![TrayMonN redacted report / Обезличенный отчёт](traymonn-report.png)](traymonn-report.png) |

Right-click the CPU icon and open **Настроить этот значок → Оформление…** to compare normal, warning, critical and missing readings. Open **Программа → Диагностика… → Копировать для отчёта…** to inspect the redacted snapshot. Review it before sharing.

Щёлкните правой кнопкой по значку CPU и откройте **Настроить этот значок → Оформление…**. Сравните нормальное состояние, предупреждение, тревогу и отсутствие данных. Пункт **Программа → Диагностика… → Копировать для отчёта…** открывает обезличенный снимок. Проверьте его перед публикацией.

## GPU temperature limits · Пороги температуры GPU

| TrayMonR | TrayMonN |
| --- | --- |
| [![TrayMonR GPU temperature thresholds / Пороги температуры GPU в TrayMonR](traymonr-thresholds.png)](traymonr-thresholds.png) | [![TrayMonN GPU temperature thresholds / Пороги температуры GPU в TrayMonN](traymonn-thresholds.png)](traymonn-thresholds.png) |

Right-click the GPU temperature icon. Choose **Настроить · Температура GPU → Пороги…** in TrayMonR or **Настроить этот значок → Пороги…** in TrayMonN. At the default settings, 82 °C falls between the warning threshold of 80 °C and the critical threshold of 90 °C.

Щёлкните правой кнопкой по значку температуры видеокарты. В TrayMonR откройте **Настроить · Температура GPU → Пороги…**, в TrayMonN — **Настроить этот значок → Пороги…**. При стандартных настройках 82 °C попадают между жёлтым порогом 80 °C и красным 90 °C.

## Icon examples · Примеры значков

[English](icons.png) · [Русский](icons.ru.png) · [Application icon / Значок программы](../../shared/TrayMon.ico)

The overview strips use the application’s [icon renderer](../../TrayMonN/TrayIcons.cs) with enlarged icons and captions for the documentation. The tray itself shows just the icons.

Для обзора [код отрисовки TrayMon](../../TrayMonN/TrayIcons.cs) нарисовал увеличенные значки. Подписи и единицы измерения добавлены для наглядности. В трее видны только сами значки.
