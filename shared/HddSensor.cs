using System.Diagnostics;
using System.Text.Json;

namespace TrayMon;

/// <summary>
/// Temperatures and health of SATA disks sitting behind a RAID controller.
///
/// Nothing in the Windows storage stack exposes them — an array is one device — but Intel RST
/// and several other controllers answer CSMI pass-through, and smartmontools speaks it. Hence
/// an external smartctl.exe instead of an API call.
///
/// Devices are discovered by `smartctl --scan-open -d csmi` (configurable, because LSI and
/// Adaptec want a different -d), so this works on any machine with such a controller and needs
/// no per-host configuration. Results are deduplicated by serial number: some drivers answer
/// with the same disk on several CSMI ports.
///
/// Everything is read from smartctl's own JSON rather than from its human-readable table. The
/// table cost three separate bugs: only attribute 194 was matched, so Samsung and Intel SATA
/// SSDs — which report temperature in 190 — had no icon at all; a disk whose WHEN_FAILED column
/// said FAILING_NOW no longer matched the pattern, so a disk vanished from the tray exactly as
/// it started to die; and NVMe and SCSI answers have no attribute table to match. smartctl picks
/// the right attribute out of its own drive database, so none of that is ours to guess.
///
/// If smartctl.exe is missing, or there is no RAID controller, this simply returns nothing and
/// the icons do not appear.
/// </summary>
public sealed class HddSensor
{
	/// <summary>One device answers in about 100 ms; ten seconds means it is not going to.</summary>
	private const int RunTimeoutMs = 10000;

	/// <summary>
	/// How long a discovered device list is trusted. It used to be kept for the lifetime of the
	/// process and dropped only when *nothing* answered, so a disk added or moved to another port
	/// while one healthy disk kept answering was never noticed — and "Опросить датчики сейчас" did
	/// not clear it either. A scan costs one more smartctl run, so it is rare rather than free.
	/// </summary>
	private const long RediscoverAfterMs = 60L * 60 * 1000;

	private readonly string _exe;
	private readonly string _scanArgs;
	private readonly Func<string, string> _run;
	private List<(string Device, string Type)> _devices;
	private long _discoveredAt;
	private bool? _safe;
	private int _rediscover;

	/// <summary>Each device's last answer while it was awake, so a disk found asleep can still be
	/// named. Only ever touched by the one reader thread the refresh flag allows.</summary>
	private readonly Dictionary<string, RaidDisk> _lastAwake = new(StringComparer.OrdinalIgnoreCase);

	/// <summary>Why the last run failed, if it did; shown by the diagnostics window.</summary>
	public string LastError { get; private set; }

	/// <summary>
	/// Devices that answered "asleep" in the last run without ever having been seen awake, so there
	/// is no name to show them under — a disk already parked when TrayMon started has no icon until
	/// it wakes. Counted so that a missing icon reads as "asleep", not as "not answering". Devices,
	/// not disks: one disk answering on two ports is two here, as nothing tells them apart.
	/// </summary>
	public int AsleepUnseen { get; private set; }

	public string ExePath => _exe;

	public bool Available => File.Exists(_exe);

	public HddSensor(ToolSettings tools = null)
	{
		_exe = PathOf(tools?.Smartctl);
		_scanArgs = tools?.SmartctlScan ?? ToolSettings.DefaultScan;
		_run = Run;
	}

	internal HddSensor(ToolSettings tools, Func<string, string> run) : this(tools) => _run = run;

	/// <summary>
	/// The file a configured <c>Tools.Smartctl</c> stands for. README calls smartctl an optional
	/// external tool, so where it lives is a setting; empty means the copy next to TrayMon.exe,
	/// which is the normal case. A relative path is resolved against the program folder and never
	/// against the working directory — under the logon task that directory is
	/// %SystemRoot%\System32, and this process holds an elevated token, so "smartctl.exe" would have
	/// meant "whatever is in System32".
	/// </summary>
	/// <remarks>
	/// One rule for the sensor that starts the tool and for the install check that vets it: the
	/// check was handed the configured text as written, so a relative path was looked up under the
	/// working directory — another file, or none, than the one that gets started.
	/// </remarks>
	internal static string PathOf(string configured) =>
		string.IsNullOrWhiteSpace(configured)
			? Path.Combine(AppContext.BaseDirectory, "smartctl.exe")
			: Path.IsPathFullyQualified(configured)
				? configured
				: Path.Combine(AppContext.BaseDirectory, configured);

	/// <summary>
	/// Every distinct disk behind the controller. Blocking, roughly 100 ms per device —
	/// call from a background task and rarely.
	/// </summary>
	public List<RaidDisk> ReadAll()
	{
		var requested = Interlocked.Exchange(ref _rediscover, 0) != 0;
		var disks = new List<RaidDisk>();
		if (!Available)
		{
			LastError = "smartctl.exe не найден: " + _exe;
			AsleepUnseen = 0;
			return disks;
		}

		// Where this runs from is checked once, not because of the icons but because of the token:
		// TrayMon holds an elevated one, the path comes out of a file the user can edit, and
		// CreateProcess would happily start whatever is sitting there.
		if (!Safe()) return disks;
		// Only this run's failure explains this run's silence. Kept from an earlier one, "smartctl
		// вернул не JSON" stayed in the tooltip after the controller was simply gone.
		LastError = null;

		if (requested || _devices is null || Environment.TickCount64 - _discoveredAt > RediscoverAfterMs)
		{
			var discovered = Discover();
			if (discovered is null) { AsleepUnseen = 0; _discoveredAt = long.MinValue / 2; return disks; }
			_devices = discovered;
			_discoveredAt = Environment.TickCount64;
			// A port absent from this scan no longer proves the cached disk's identity.
			var present = _devices.Select(d => PortKey(d.Device, d.Type)).ToHashSet(StringComparer.OrdinalIgnoreCase);
			foreach (var device in _lastAwake.Keys.Where(d => !present.Contains(d)).ToArray())
				_lastAwake.Remove(device);
		}
		var answers = new List<(string Key, RaidDisk Disk)>();
		var asleep = 0;
		var unseen = 0;

		foreach (var (device, type) in _devices)
		{
			// -H rides along in the query that was already being made: a disk that is failing
			// matters more than a disk that is warm, and it costs no extra process and no extra
			// poll — the same run, the same ten minutes, one more flag.
			// -n standby,0 leaves a sleeping HDD asleep: waking a parked drive every ten minutes
			// to read its temperature costs the drive far more than the reading is worth.
			using var json = RunJson($"-j -H -A -i -n standby,0 -d {type} {device}");
			if (json is null || json.RootElement.ValueKind != JsonValueKind.Object)
			{
				LastError ??= "неполный ответ smartctl для " + device;
				continue;
			}
			var port = PortKey(device, type);

			var root = json.RootElement;
			// smartctl checks the power mode before anything else and stops there: no identity, no
			// health, no temperature — so a sleeping disk was dropped below as "no answer", its icon
			// went grey as "не отвечает", and a disk marked as required reported its data lost
			// every time it parked. It is the same disk, last seen healthy or not.
			if (Sleeping(root))
			{
				asleep++;
				if (!_lastAwake.TryGetValue(port, out var last)) { unseen++; continue; }
				answers.Add((last.SourceKey, last with { Temp = null, Asleep = true, PreviousHealth = true }));
				continue;
			}

			var temp = Nested(root, "temperature", "current");
			var health = Health(root);
			// Health without a temperature is still an answer, and the most important one there
			// is: a disk whose firmware reports no temperature used to be dropped here — before the
			// SMART verdict was even looked at — so a failing disk produced no icon, no red plate
			// and no event.
			if (temp is null && health.Length == 0)
			{
				LastError ??= "нет температуры и вердикта SMART для " + device;
				continue;
			}

			var serial = Text(root, "serial_number") ?? "";
			var name = Text(root, "model_name") ?? Text(root, "device_model") ?? "RAID disk";
			var disk = new RaidDisk(name.Trim(), temp, serial, health) { Port = port };
			answers.Add((disk.SourceKey, disk));
		}
		disks = Distinct(answers);
		// Resolve simultaneous replies first. A new verdict on any port supersedes history.
		for (var i = 0; i < disks.Count; i++)
		{
			var disk = disks[i];
			if (disk.Asleep) continue;
			if (disk.Health.Length != 0)
				disk = disk with { HealthAt = DateTime.Now };
			else if (!string.IsNullOrWhiteSpace(disk.Serial) &&
				_lastAwake.Values.FirstOrDefault(d => d.SourceKey == disk.SourceKey) is { HealthAt: not null } previous)
				disk = disk with { Health = previous.Health, HealthAt = previous.HealthAt, PreviousHealth = true };
			disks[i] = disk;
			foreach (var answer in answers.Where(a => a.Key.Equals(disk.SourceKey, StringComparison.OrdinalIgnoreCase)))
				_lastAwake[answer.Disk.Port] = disk with { Port = answer.Disk.Port };
		}
		if (disks.Any(d => d.ConflictingHealth)) LastError = "разные вердикты SMART для одного серийного номера";

		// Nothing answered: the controller or the disks changed, so look again next time. A disk
		// that answered "asleep" did answer — rescanning for it would only cost another run.
		if (disks.Count == 0 && asleep == 0) _devices = null;
		// LastError was cleared before this pass. A healthy neighbour cannot clear a failed port.
		AsleepUnseen = unseen;
		return disks;
	}

	private static string PortKey(string device, string type) => Uri.EscapeDataString(type) + "/" + Uri.EscapeDataString(device);

	/// <summary>
	/// One entry per disk, in port order: the same disk answering on another port is dropped, and a
	/// live answer beats the copy of a sleeping one whichever port was asked first. First-come used to
	/// decide that too, so a disk that woke between two queries showed "asleep" and no temperature
	/// while its fresh reading on the second port was thrown away as the duplicate.
	/// </summary>
	internal static List<RaidDisk> Distinct(List<(string Key, RaidDisk Disk)> answers)
	{
var disks = new List<RaidDisk>();
		foreach (var group in answers.GroupBy(a => a.Key, StringComparer.OrdinalIgnoreCase))
		{
			var live = group.Select(a => a.Disk).Where(d => !d.Asleep).ToArray();
			if (live.Length == 0) { disks.Add(group.First().Disk); continue; }
			var failed = live.FirstOrDefault(d => Failing(d.Health));
			var healthy = live.Any(d => !string.IsNullOrEmpty(d.Health) && !Failing(d.Health));
			disks.Add(live[0] with
			{
				Temp = live.Max(d => d.Temp),
				Health = failed?.Health ?? (healthy ? "PASSED" : ""),
				ConflictingHealth = failed is not null && healthy,
			});
		}
		return disks;
	}

	/// <summary>
	/// Whether smartctl stopped at the power check. Newer versions say so in <c>power_mode</c>,
	/// all of them in a message — "Device is in STANDBY mode, exit(0)" — and in neither case is
	/// there an identity section, which is what tells it apart from a disk merely reporting its
	/// power state alongside everything else.
	/// </summary>
	private static bool Sleeping(JsonElement root)
	{
		if (root.TryGetProperty("model_name", out _) || root.TryGetProperty("device_model", out _) ||
			root.TryGetProperty("serial_number", out _)) return false;
		if (root.TryGetProperty("power_mode", out var mode) && Text(mode, "name") is { } name &&
			(name.StartsWith("STANDBY", StringComparison.OrdinalIgnoreCase) ||
			 name.StartsWith("SLEEP", StringComparison.OrdinalIgnoreCase))) return true;
		if (!root.TryGetProperty("smartctl", out var tool) || tool.ValueKind != JsonValueKind.Object || !tool.TryGetProperty("messages", out var messages) ||
			messages.ValueKind != JsonValueKind.Array) return false;
		foreach (var message in messages.EnumerateArray())
		{
			var text = Text(message, "string");
			if (text is null || !text.StartsWith("Device is in ", StringComparison.Ordinal)) continue;
			if (text.Contains("STANDBY", StringComparison.Ordinal) || text.Contains("SLEEP", StringComparison.Ordinal))
				return true;
		}
		return false;
	}

	/// <summary>
	/// Forgets the device list, so the next read scans again. "Опросить датчики сейчас" exists for
	/// the moment right after the hardware changed, which is exactly when a cached list is wrong.
	/// </summary>
	public void Rediscover() => Interlocked.Exchange(ref _rediscover, 1);

	/// <summary>Where the tool is weakly protected but is started anyway — see <see cref="Safe"/>.
	/// Shown by the diagnostics window and by <c>--once</c>.</summary>
	public string Note { get; private set; }

	/// <summary>
	/// Whether this smartctl may be started at all. The path is configurable and this process runs
	/// elevated, so a tool an ordinary process can replace is a way to have anything executed with
	/// an administrator token.
	///
	/// Refusing is only worth it where it buys something, and that is the narrow case: the
	/// program's own folder is protected and the configured tool is somewhere weaker — the
	/// settings file redirecting an elevated process out of a safe folder. When the program folder
	/// itself is writable by a non-administrator, TrayMon.exe and every DLL beside it can be
	/// replaced just as easily; refusing to start smartctl there changes nothing about the risk and
	/// silently costs the RAID temperatures, which is exactly what it did on a live machine.
	/// Checked once: an ACL is not free and does not move.
	/// </summary>
	/// <remarks>
	/// The verdict is cached only once both checks have returned. It used to be set to "safe" before
	/// they ran, so a check that threw left it there, and every later run started the tool unchecked.
	/// </remarks>
	private bool Safe()
	{
		if (_safe.HasValue) return _safe.Value;
		var install = Autostart.CheckFolder(AppContext.BaseDirectory);
		var target = Autostart.CheckFile(_exe);
		var refusal = Autostart.ExternalRefusal(install, target);
		if (refusal is not null)
		{
			if (install.Error is null && target.Error is null) _safe = false;
			LastError = "smartctl.exe не запущен: " + refusal;
			return false;
		}
		if (target.Writable || target.Error is not null)
		{
			Note = "smartctl.exe запускается из папки, доступной на запись (" + (target.Who ?? "права инструмента не проверены") + "). " +
				   $"{Product.Name} работает с правами администратора, поэтому подменённый файл получил бы их же — " +
				   $"но то же верно и для самого {Product.Name}.exe рядом с ним";
		}
		_safe = true;
		return true;
	}

	/// <summary>True when the disk reported anything other than a clean bill of health.</summary>
	public static bool Failing(string health) =>
		!string.IsNullOrEmpty(health) &&
		!health.Equals("PASSED", StringComparison.OrdinalIgnoreCase) &&
		!health.Equals("OK", StringComparison.OrdinalIgnoreCase);

	private static string Health(JsonElement root)
	{
		if (!root.TryGetProperty("smart_status", out var status)) return "";
		if (status.ValueKind != JsonValueKind.Object || !status.TryGetProperty("passed", out var passed)) return "";
		return passed.ValueKind switch { JsonValueKind.True => "PASSED", JsonValueKind.False => "FAILING_NOW", _ => "" };
	}

	private static string Text(JsonElement root, string name) =>
		root.ValueKind == JsonValueKind.Object && root.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.String
			? value.GetString()
			: null;

	private static double? Nested(JsonElement root, string outer, string inner)
	{
		if (!root.TryGetProperty(outer, out var section)) return null;
		if (section.ValueKind != JsonValueKind.Object || !section.TryGetProperty(inner, out var value)) return null;
		return value.ValueKind == JsonValueKind.Number && value.TryGetDouble(out var d) && double.IsFinite(d) ? d : null;
	}

	private List<(string Device, string Type)> Discover()
	{
		var found = new List<(string, string)>();
		using var json = RunJson("-j " + _scanArgs);
		if (json is null || json.RootElement.ValueKind != JsonValueKind.Object ||
			!json.RootElement.TryGetProperty("devices", out var devices) ||
			devices.ValueKind != JsonValueKind.Array)
		{
			LastError ??= "smartctl не подтвердил перечень портов";
			return null;
		}
		foreach (var device in devices.EnumerateArray())
		{
			var name = Text(device, "name");
			var type = Text(device, "type");
			// Both go straight onto a command line, so anything that would split or requote the
			// arguments is refused rather than escaped. Real values look like "/dev/csmi0,0"
			// and "csmi"; nothing legitimate here contains whitespace or a quote.
			if (!Plain(name) || (type is not null && !Plain(type))) continue;
			if (!string.IsNullOrEmpty(name)) found.Add((name, string.IsNullOrEmpty(type) ? "auto" : type));
		}
		return found;
	}

	private static bool Plain(string value) =>
		!string.IsNullOrEmpty(value) && value.All(c => !char.IsWhiteSpace(c) && c != '"' && c != '\'');

	/// <summary>Runs smartctl and parses its JSON; null when it did not run or did not answer.</summary>
	private JsonDocument RunJson(string args)
	{
		var output = _run(args);
		if (string.IsNullOrWhiteSpace(output)) return null;
		try { return JsonDocument.Parse(output); }
		catch (JsonException ex)
		{
			LastError = "smartctl вернул не JSON: " + ex.Message;
			return null;
		}
	}

	private string Run(string args)
	{
		try
		{
			using var p = Process.Start(new ProcessStartInfo(_exe, args)
			{
				CreateNoWindow = true,
				UseShellExecute = false,
				RedirectStandardOutput = true,
				// stderr is deliberately left alone. Redirecting a pipe nobody reads is a
				// deadlock waiting for an unusual CSMI answer: the pipe fills at about 4 KB,
				// smartctl blocks writing to it, stops writing stdout and never closes it, and
				// the read below never returns.
				RedirectStandardError = false,
			});

			// Started before the wait, not read to the end before it. ReadToEnd blocks until the
			// child closes stdout, so the timeout underneath it was never reached: a smartctl
			// stuck on a dying disk — the very case the timeout was written for — held the
			// refresh flag for ever, greyed out every RAID icon and outlived the process.
			var reader = p.StandardOutput.ReadToEndAsync();
			if (!p.WaitForExit(RunTimeoutMs))
			{
				LastError = "smartctl не ответил за " + RunTimeoutMs / 1000 + " с: " + args;
				try { p.Kill(entireProcessTree: true); } catch (Exception) { /* already gone */ }
				try { reader.Wait(1000); } catch (Exception) { /* the pipe dies with the child */ }
				return null;
			}
			p.WaitForExit();   // lets the reader finish now that the child is done
			try { return reader.GetAwaiter().GetResult(); }
			catch (Exception) { return null; }
		}
		catch (Exception ex)
		{
			LastError = ex.GetType().Name + ": " + ex.Message;
			return null;   // smartctl missing or refused to run; icons just stay away
		}
	}
}
