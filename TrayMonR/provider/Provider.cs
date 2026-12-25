using System.Security.Principal;
using System.Text;
using System.Text.Json;

namespace TrayMon;

// The provider shares the tray application's hardware and installation checks.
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
    static int Main(string[] args)
    {
        Console.InputEncoding = Console.OutputEncoding = new UTF8Encoding(false);
        if (args is ["--setup", .. var command]) return SetupActions.Run(command);
        var startup = new object();
        var output = new object();
        var active = new List<Task>();
        LhmSensor sensor = null;
        HddSensor raid = null;
        try
        {
            while (Console.ReadLine() is { } line)
            {
                active.RemoveAll(task => task.IsCompleted);
                var input = line;
                active.Add(Task.Run(() =>
                {
                    long id = 0;
                    object result = null;
                    try
                    {
                        using var document = JsonDocument.Parse(input);
                        id = document.RootElement.GetProperty("id").GetInt64();
                        result = Respond(document.RootElement.GetProperty("request"));
                    }
                    catch (Exception) { /* Notify only the failed request. */ }
                    string reply;
                    try { reply = JsonSerializer.Serialize(new { id, result }); }
                    catch (Exception) { reply = JsonSerializer.Serialize(new { id, result = (object)null }); }
                    lock (output) Console.WriteLine(reply);
                }));
            }
        }
        finally
        {
            Task.WaitAll(active.ToArray(), 3000);
            sensor?.Dispose();
        }
        return 0;

        object Respond(JsonElement request)
        {
            var action = request.GetProperty("action").GetString();
            if (action is "slow" or "wear")
            {
                // Only construction is shared. The board and storage readers have independent locks.
                lock (startup) sensor ??= new LhmSensor(request.GetProperty("sensors").Deserialize<SensorSettings>());
                if (action == "slow")
                {
                    var r = sensor.ReadSlow();
                    return new { r.CpuTemp, r.CpuPackage, r.Fans, sensor.Available, sensor.DriverBlocked,
                        sensor.Ring0Note, sensor.LastError };
                }
                var known = request.GetProperty("models").Deserialize<string[]>();
                sensor.RefreshDiskTemps(model => known.Count(s => string.Equals(DiskReading.ModelName(s), DiskReading.ModelName(model), StringComparison.OrdinalIgnoreCase)));
                return sensor.DiskTemps();
            }
            if (action == "raid")
            {
                if (raid is null)
                {
                    var tools = request.TryGetProperty("tools", out var supplied) && supplied.ValueKind == JsonValueKind.Object
                        ? supplied.Deserialize<ToolSettings>() : new ToolSettings();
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
                if (!Path.IsPathFullyQualified(file)) return null;
                var install = Autostart.CheckFolder(AppContext.BaseDirectory);
                var target = Autostart.CheckFile(file);
                var refusal = Autostart.ExternalRefusal(install, target);
                return new { permission = (object)refusal ?? true,
                    clean = refusal is null && install.Error is null && target.Error is null };
            }
            if (action == "state") return Autostart.IsEnabled;
            if (action is "task" or "inspect")
            {
                var state = Autostart.State(out var command, out var note);
                var task = new { state = state.ToString(), command, note };
                if (action == "task") return task;
                var config = Config.Read();
                if (config.LoadError is not null) return new { task, error = "Не удалось прочитать TrayMon.json." };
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
                var confirmed = request.TryGetProperty("replace", out var previous) ? previous.GetString() : null;
                return SetupActions.Enable(Config.Read(), confirmed) ?? "Автозапуск включён.";
            }
            return null;
        }
    }
}
