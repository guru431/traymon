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
                    return new { r.CpuTemp, r.Fans, sensor.Available, sensor.DriverBlocked };
                }
                var known = request.GetProperty("models").Deserialize<string[]>();
                sensor.RefreshDiskTemps(model => known.Count(s => string.Equals(s, model, StringComparison.OrdinalIgnoreCase)));
                return sensor.DiskTemps();
            }
            if (action == "raid")
            {
                raid ??= new HddSensor(config.Tools);
                if (request.GetProperty("refresh").GetBoolean()) raid.Rediscover();
                return raid.ReadAll().Select(d => new { d.Name, d.Temp, d.SourceKey, d.Asleep, d.Health,
                    Failed = string.IsNullOrEmpty(d.Health) ? (bool?)null : HddSensor.Failing(d.Health) }).ToArray();
            }
            if (action == "log")
            {
                var file = request.GetProperty("path").GetString();
                return Autostart.ExternalRefusal(Autostart.CheckFolder(AppContext.BaseDirectory),
                    Autostart.CheckFile(file)) is null;
            }
            if (action == "state") return Autostart.IsEnabled;
            if (action == "shortcut")
                return Autostart.CreateShortcut(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
                    out var path, out var error) ? path : error;
            if (action == "uninstall")
                return string.Join("\n", Autostart.Uninstall(alsoSettings: false));
            if (action == "disable")
                return Autostart.Disable(out var note) && !Autostart.IsEnabled ? "Автозапуск выключен." : note;
            if (action == "enable")
            {
                if (config.LoadError is not null) return "Не удалось прочитать TrayMon.json.";
                var tool = HddSensor.PathOf(config.Tools.Smartctl);
                foreach (var file in Directory.EnumerateFiles(AppContext.BaseDirectory, "TrayMon.Provider.*.json"))
                    if (Autostart.UnsafeToRun(file, out _) || Autostart.LastCheckError is not null)
                        return "Не удалось подтвердить защиту настроек модуля датчиков.";
                return Autostart.Enable(false, File.Exists(tool) ? tool : config.Tools.Smartctl, out var why)
                    && Autostart.IsEnabled ? "Автозапуск включён." : why;
            }
            return null;
        }
    }
}
