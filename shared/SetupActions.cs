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
                Console.WriteLine(Status(state));
                return 0;
            }
            var error = Execute(args);
            if (error is null) return 0;
            Console.WriteLine(error);
        }
        catch (Exception ex) { Console.WriteLine(ex.Message); }
        return 1;
    }

    internal static string Status(Autostart.TaskState state) => state switch
    {
        Autostart.TaskState.Ours => "enabled",
        Autostart.TaskState.None or Autostart.TaskState.Disabled => "disabled",
        Autostart.TaskState.Foreign => "foreign",
        _ => "unknown",
    };

    internal static string Enable(Config config, string confirmedCommand = null, string legacy = null)
    {
        if (config.LoadError is not null) return "Не удалось прочитать TrayMon.json.";
        return Autostart.Enable(confirmedCommand, config.Tools.Smartctl, out var why, legacy)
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

        if (state is Autostart.TaskState.Foreign or Autostart.TaskState.Broken)
        {
            Console.WriteLine("Задача автозапуска принадлежит другой установке, учётной записи или изменена. Она оставлена без изменений.");
            return null;
        }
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

    internal static bool Preserved(string name) =>
        System.Text.RegularExpressions.Regex.IsMatch(name,
            @"^(?:TrayMon\.json(?:\.bad|\.[^.\\/]+(?:\.[^.\\/]+)*\.(?:conflict|rollback))?|TrayMon\.csv(?:\.1|\.old(?:\.[0-9]+)?)?|smartctl\.exe|drivedb\.h)\z",
            System.Text.RegularExpressions.RegexOptions.IgnoreCase | System.Text.RegularExpressions.RegexOptions.CultureInvariant);

    internal static string CheckContents(DirectoryInfo directory, bool update)
    {
        foreach (var entry in directory.EnumerateFileSystemInfos())
        {
            if (entry.Attributes.HasFlag(FileAttributes.ReparsePoint))
                return $"Папка установки содержит ссылку: {entry.Name}";
            if (!update && (entry is not FileInfo || !Preserved(entry.Name)))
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
