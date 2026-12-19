namespace TrayMon;

internal static class SetupActions
{
    internal static int Run(string[] args)
    {
        Console.OutputEncoding = new System.Text.UTF8Encoding(false);
        try
        {
            if (args is ["status" or "status-legacy", var folder])
            {
                var executable = Path.Combine(folder, Product.Name + ".exe");
                var legacy = args[0] == "status-legacy" ? Path.Combine(folder, "TrayMon.exe") : null;
                var state = Autostart.StateFor(executable, legacy, out _, out _);
                Console.WriteLine(state == Autostart.TaskState.Ours ? "enabled" :
                    state is Autostart.TaskState.Unreadable or Autostart.TaskState.Broken ? "unknown" : "disabled");
                return 0;
            }
            var error = Execute(args);
            if (error is null) return 0;
            Console.WriteLine(error);
        }
        catch (Exception ex) { Console.WriteLine(ex.Message); }
        return 1;
    }

    internal static string Enable(Config config, string confirmedCommand = null, string legacy = null)
    {
        if (config.LoadError is not null) return "Не удалось прочитать TrayMon.json.";
        var tool = HddSensor.PathOf(config.Tools.Smartctl);
        foreach (var file in Directory.EnumerateFiles(AppContext.BaseDirectory, Product.Name + ".Provider.*.json"))
            if (Autostart.UnsafeToRun(file, out _) || Autostart.LastCheckError is not null)
                return "Не удалось подтвердить защиту настроек модуля датчиков.";
        return Autostart.Enable(confirmedCommand, File.Exists(tool) ? tool : config.Tools.Smartctl, out var why, legacy)
            ? null : why ?? "Не удалось подтвердить автозапуск.";
    }

    private static string Execute(string[] args)
    {
        if (args is ["check-new" or "check-update", var path])
            return CheckDestination(path, args[0] == "check-update");
        if (args is not ["enable" or "enable-legacy" or "disable" or "disable-legacy"])
            return "Неизвестное действие установки.";

        var executable = Autostart.ExePath;
        if (executable is null) return $"Файл {Product.Name}.exe не найден.";
        var legacy = args[0].EndsWith("-legacy", StringComparison.Ordinal)
            ? Path.Combine(AppContext.BaseDirectory, "TrayMon.exe") : null;
        var state = Autostart.StateFor(executable, legacy, out var command, out _);
        if (args[0].StartsWith("enable", StringComparison.Ordinal))
            return state == Autostart.TaskState.Ours && SamePath(command, executable)
                ? null : Enable(Config.Read(), legacy: legacy);

        if (state == Autostart.TaskState.Foreign && !SamePath(command, executable) && !SamePath(command, legacy))
            return null;
        if (!Autostart.Disable(out var error, legacy)) return error;
        return Autostart.StateFor(executable, legacy, out _, out _) == Autostart.TaskState.None
            ? null : "Не удалось подтвердить удаление задачи автозапуска.";
    }

    private static bool SamePath(string left, string right) =>
        left is not null && string.Equals(left, right, StringComparison.OrdinalIgnoreCase);

    private static string CheckDestination(string path, bool update)
    {
        var target = new DirectoryInfo(path);
        if (target.Parent is null || !Path.IsPathFullyQualified(path) || path.StartsWith(@"\\") ||
            new DriveInfo(target.Root.FullName).DriveType != DriveType.Fixed)
            return "Выберите отдельную папку на локальном диске.";

        var existing = target;
        while (!existing.Exists && existing.Parent is { } parent)
            existing = parent;
        for (var dir = target; dir is not null; dir = dir.Parent)
        {
            // The destination must remain the same between validation and Inno Setup's writes.
            var attributes = dir.Attributes;
            if (attributes == (FileAttributes)(-1)) continue;
            if (attributes.HasFlag(FileAttributes.ReparsePoint) || !attributes.HasFlag(FileAttributes.Directory))
                return $"Выберите обычную папку установки. Путь содержит ссылку или файл: {dir.FullName}";
        }
        if (Autostart.WritableByNonAdmins(existing.FullName, out var who, includeFutureChildren: true))
            return $"Папка установки должна быть защищена от записи без прав администратора. {who}\n" +
                "Выберите папку в Program Files или другую защищённую папку.";
        if (Autostart.LastCheckError is { } error)
            return "Не удалось проверить права на папку установки. " + error;

        return target.Exists ? CheckContents(target, update) : null;
    }

    private static string CheckContents(DirectoryInfo directory, bool update)
    {
        foreach (var entry in directory.EnumerateFileSystemInfos())
        {
            if (entry.Attributes.HasFlag(FileAttributes.ReparsePoint))
                return $"Папка установки содержит ссылку: {entry.Name}";
            if (!update && (entry is not FileInfo || !new[] { "TrayMon.json", "TrayMon.json.bad",
                    "TrayMon.json.conflict", "TrayMon.json.rollback", "TrayMon.csv", "smartctl.exe", "drivedb.h" }
                .Contains(entry.Name, StringComparer.OrdinalIgnoreCase)))
                return "Выберите пустую папку. В указанной папке уже есть другие файлы или другая установка.";
            if (entry is DirectoryInfo child)
            {
                if (Autostart.WritableByNonAdmins(child.FullName, out _, includeFutureChildren: true) ||
                    Autostart.LastCheckError is not null) return $"Не удалось подтвердить защиту папки {child.Name}.";
                if (CheckContents(child, update) is { } error) return error;
            }
            if (entry is FileInfo && (Autostart.UnsafeToRun(entry.FullName, out _) || Autostart.LastCheckError is not null))
                return $"Не удалось подтвердить защиту файла {entry.Name}.";
        }
        return null;
    }
}
