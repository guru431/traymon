using System.Security.Principal;
using System.Text;
using System.Text.Json;

namespace TrayMon;

// Loaded by the absolute path to dotnet.exe. Autostart.ExePath then resolves
// the adjacent TrayMon.exe, which in this directory is the native binary.
internal static class TrayApp
{
    internal static bool IsElevated => new WindowsPrincipal(WindowsIdentity.GetCurrent())
        .IsInRole(WindowsBuiltInRole.Administrator);

    internal static bool OwnsIconGuid(Guid guid)
    {
        if (!guid.ToString().StartsWith("6f2a1c40-9d3b-4f7e-a1c2-7c9e5b0000", StringComparison.Ordinal)) return false;
        return guid.ToByteArray()[15] is >= 1 and <= 12 or >= 0x11 and <= 0x14 or >= 0x21 and <= 0x28
            or >= 0x31 and <= 0x38 or >= 0x41 and <= 0x44 or >= 0x51 and <= 0x57
            or >= 0x61 and <= 0x68 or >= 0x71 and <= 0x7c;
    }

    [STAThread]
    static void Main()
    {
        Console.InputEncoding = Console.OutputEncoding = new UTF8Encoding(false);
        var config = Config.Read();
        LhmSensor sensor = null;
        HddSensor raid = null;
        try
        {
            while (Console.ReadLine() is { } line)
            {
                try
                {
                    using var document = JsonDocument.Parse(line);
                    var result = Respond(document.RootElement);
                    Console.WriteLine(JsonSerializer.Serialize(result));
                }
                catch (Exception) { Console.WriteLine("null"); }
            }
        }
        finally { sensor?.Dispose(); }

        object Respond(JsonElement request)
        {
            var action = request.GetProperty("action").GetString();
            if (action is "slow" or "wear")
            {
                sensor ??= new LhmSensor(config.Sensors);
                if (action == "slow")
                {
                    var r = sensor.ReadSlow();
                    return new { r.CpuTemp, r.CpuPackage, r.Fans, sensor.Available, sensor.DriverBlocked,
                        sensor.Ring0Note, sensor.LastError };
                }
                var known = request.GetProperty("models").Deserialize<string[]>();
                sensor.RefreshDiskTemps(model => known.Count(s => string.Equals(s, model, StringComparison.OrdinalIgnoreCase)));
                return sensor.DiskTemps();
            }
            if (action == "raid")
            {
                if (raid is null)
                {
                    var tools = request.TryGetProperty("tools", out var supplied) && supplied.ValueKind == JsonValueKind.Object
                        ? supplied.Deserialize<ToolSettings>() : config.Tools;
                    if (!ToolSettings.ScanAllowed(tools.SmartctlScan)) tools.SmartctlScan = ToolSettings.DefaultScan;
                    raid = new HddSensor(tools);
                }
                if (request.GetProperty("refresh").GetBoolean()) raid.Rediscover();
                var disks = raid.ReadAll().Select(d => new { d.Name, d.Temp, d.SourceKey, d.Asleep, d.Health,
                    d.PreviousHealth, HealthAt = d.HealthAt?.ToString("dd.MM.yyyy HH:mm"),
                    Failed = string.IsNullOrEmpty(d.Health) ? (bool?)null : HddSensor.Failing(d.Health) }).ToArray();
                return new { disks, raid.LastError, raid.Note, raid.AsleepUnseen, raid.Available };
            }
            if (action == "log")
            {
                var file = request.GetProperty("path").GetString();
                var refusal = Autostart.ExternalRefusal(Autostart.CheckFolder(AppContext.BaseDirectory),
                    Autostart.CheckFile(file));
                return (object)refusal ?? true;
            }
            if (action == "state") return Autostart.IsEnabled;
            if (action is "task" or "inspect")
            {
                var state = Autostart.State(out var command, out var note);
                var task = new { state = state.ToString(), command, note };
                if (action == "task") return task;
                var folder = AppContext.BaseDirectory;
                var tool = HddSensor.PathOf(config.Tools.Smartctl);
                var smartctl = File.Exists(tool) ? tool : config.Tools.Smartctl;
                var refused = Autostart.InstallUnsafe(smartctl, out var reason);
                var error = Autostart.LastCheckError;
                return new { task, refused, reason, error, owner = Autostart.OwnerOf(folder),
                    owners = Autostart.ForeignOwners(smartctl), tool, found = File.Exists(tool) };
            }
            if (action == "shortcut")
                return Autostart.CreateShortcut(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
                    out var path, out var error) ? path : error;
            if (action == "uninstall")
                return string.Join("\n", Autostart.Uninstall(request.TryGetProperty("settings", out var settings) && settings.GetBoolean()));
            if (action == "disable")
                return Autostart.Disable(out var note) && !Autostart.IsEnabled ? "Автозапуск выключен." : note;
            if (action == "enable")
            {
                if (config.LoadError is not null) return "Не удалось прочитать TrayMon.json.";
                var tool = HddSensor.PathOf(config.Tools.Smartctl);
                foreach (var file in Directory.EnumerateFiles(AppContext.BaseDirectory, "TrayMon.Provider.*.json"))
                    if (Autostart.UnsafeToRun(file, out _) || Autostart.LastCheckError is not null)
                        return "Не удалось подтвердить защиту настроек модуля датчиков.";
                var replace = request.TryGetProperty("replace", out var previous) &&
                    Autostart.State(out var command, out _) == Autostart.TaskState.Foreign &&
                    previous.GetString() == command;
                return Autostart.Enable(replace, File.Exists(tool) ? tool : config.Tools.Smartctl, out var why)
                    && Autostart.IsEnabled ? "Автозапуск включён." : why ?? "Не удалось подтвердить автозапуск.";
            }
            return null;
        }
    }
}
