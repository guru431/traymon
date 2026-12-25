using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace TrayMon;

/// <summary>Per-icon settings the user can change from the tray menu.</summary>
public sealed class IconSettings
{
	/// <summary>
	/// Settings of an icon nobody has ever touched. Shared by every such icon and never written
	/// to: <see cref="Config.Get"/> hands this out instead of inserting an entry, so merely
	/// reading a setting on every tick cannot grow the dictionary or the file on disk.
	/// </summary>
	internal static readonly IconSettings Default = new();
	internal IconSettings Copy() => (IconSettings)MemberwiseClone();

	public bool Enabled { get; set; } = true;

	/// <summary>Plate colour as #RRGGBB; null keeps the built-in colour of that metric.</summary>
	public string Color { get; set; }

	/// <summary>Tooltip caption; null keeps the built-in one.</summary>
	public string Label { get; set; }

	/// <summary>Colour of the digits: "light", "dark", or null to pick by the plate colour.</summary>
	public string Ink { get; set; }

	/// <summary>Value at which the plate turns yellow; null keeps the built-in threshold.</summary>
	public double? Warn { get; set; }

	/// <summary>Value at which the plate turns red; null keeps the built-in threshold.</summary>
	public double? Crit { get; set; }

	/// <summary>
	/// False switches threshold colouring off for this icon — the plate then always shows its
	/// own colour. A flag rather than a pair of unreachable thresholds: writing 1e9 into Warn
	/// and Crit destroyed whatever the user had set, and the file is meant to be read by people.
	/// Null means "on", so the entry only appears once somebody turns it off.
	/// </summary>
	public bool? Alerts { get; set; }

	/// <summary>
	/// Whether a transition into the red raises a balloon. Null means the built-in choice for
	/// that metric — on for the ones that mean hardware is failing (a RAID disk, a stopped fan,
	/// free space, the UPS), off for everything else.
	/// </summary>
	public bool? NotifyOnCritical { get; set; }

	/// <summary>
	/// True marks this source as one the machine is expected to have: losing it is then an event
	/// of its own, reported once and counted in the summary icon, instead of a grey plate nobody
	/// notices. Null and false mean "optional", which is what every source is by default — a new
	/// machine must not raise an alarm for every technology it does not carry.
	/// </summary>
	public bool? Required { get; set; }

	/// <summary>
	/// What a fan reading of zero means here: <c>alarm</c> (any standstill is a failure, the
	/// built-in choice), <c>zero-ok</c> (a fan with a legitimate zero-rpm mode — only a fan that
	/// stops while its duty cycle is being driven is alarming) or <c>off</c> (watch the speed,
	/// never raise an alarm). Null is <c>alarm</c>.
	/// </summary>
	public string Stall { get; set; }

	/// <summary>
	/// For the free-space icons only: an extra condition in gigabytes left. Five per cent of a
	/// 16 TB array and five per cent of a 120 GB system volume are the same percentage and a
	/// completely different practical risk, so the percentage thresholds alone could not express
	/// both. Whichever condition is worse decides the colour, and the tooltip says which fired.
	/// </summary>
	public double? WarnGb { get; set; }

	public double? CritGb { get; set; }
}

/// <summary>
/// Where to ask for the UPS reading. The defaults fit a UPS on a serial port of this machine,
/// published over SNMP by PowerChute; another host or community only needs the file edited.
/// The setters keep the default when the file hands over an empty value — the file is meant to
/// be edited by hand, and a blank community must not stop the program from starting.
/// </summary>
public sealed class UpsSettings
{
	private string _host = "127.0.0.1";
	private int _port = 161;
	internal bool InvalidPort, InvalidTimeout;
	private string _community = "public";
	private int _timeoutMs = 1500;

	public string Host
	{
		get => _host;
		set { if (!string.IsNullOrWhiteSpace(value)) _host = value; }
	}

	public int Port
	{
		get => _port;
		set { if (value is > 0 and <= 65535) _port = value; else InvalidPort = true; }
	}

	public string Community
	{
		get => _community;
		set { if (!string.IsNullOrWhiteSpace(value)) _community = value; }
	}

	/// <summary>
	/// How long to wait for the answer. 1.5 s is plenty for an agent on the loopback, but a
	/// network card of a UPS a few hops away can be slower — hence a setting rather than a
	/// constant. The query runs off the UI thread, so a longer wait costs nothing on a tick.
	/// </summary>
	public int TimeoutMs
	{
		get => _timeoutMs;
		set { if (value is >= 200 and <= 30000) _timeoutMs = value; else InvalidTimeout = true; }
	}
}

/// <summary>
/// Which adapters are not a physical NIC. PDH reports adapter descriptions, so virtual
/// switches, tunnels and capture drivers can only be told apart by name — and any fixed list
/// is wrong on some machine, which is why this one is editable while poll intervals are not.
/// </summary>
public sealed class NetSettings
{
	public static readonly string[] BuiltInNotPhysical =
	{
		"Loopback", "isatap", "Teredo", "vEthernet", "Virtual", "Pseudo", "Npcap",
		"WAN Miniport", "Bluetooth", "QoS", "Filter",
	};

	private List<string> _notPhysical;
	private List<string> _include;

	/// <summary>
	/// Substrings that mark an adapter as virtual; null leaves the setting alone, an empty list
	/// restores the built-in filters. Empty and null
	/// entries are dropped: <c>[""]</c> matches every description and used to hide every adapter,
	/// and a literal <c>null</c> in the list threw once every six seconds inside the network family.
	/// </summary>
	public List<string> NotPhysical
	{
		get => _notPhysical;
		set
		{
			if (value is null) return;
			var clean = value.Where(s => !string.IsNullOrWhiteSpace(s)).ToList();
			_notPhysical = clean.Count > 0 ? clean : null;
		}
	}

	/// <summary>
	/// Substrings of the adapters to keep, whatever the denylist says. Deliberately a second
	/// list rather than a rewrite of the first: switching on the VPN or the virtual adapter you
	/// actually care about used to mean copying the whole built-in denylist out of the README and
	/// editing it — and every substring forgotten on the way brought back a Bluetooth or Teredo
	/// icon. Empty means "everything the denylist allows".
	/// </summary>
	public List<string> Include
	{
		get => _include;
		set
		{
			if (value is null) return;
			var clean = value.Where(s => !string.IsNullOrWhiteSpace(s)).ToList();
			_include = clean.Count > 0 ? clean : null;
		}
	}

	/// <summary>
	/// Link speed in Mbit/s to use for the "percent of the link" colour, per adapter substring.
	/// A driver that does not fill Current Bandwidth in leaves the utilisation unknown, and a
	/// Wi-Fi link rate is not a capacity at all — so this is the only honest way to say what the
	/// percentage should be measured against. Zero and negative values are ignored.
	/// </summary>
	public Dictionary<string, double> Bandwidth { get; set; }

	[JsonIgnore]
	public string[] Filters => _notPhysical is { Count: > 0 } ? _notPhysical.ToArray() : BuiltInNotPhysical;

	[JsonIgnore]
	public string[] Included => _include is { Count: > 0 } ? _include.ToArray() : Array.Empty<string>();

	/// <summary>The configured link speed for this adapter description, or null. Of several
	/// matching substrings the longest wins. The first one found used to: that is file order only
	/// as long as a Dictionary happens to enumerate in insertion order, which it does not promise,
	/// and "Ethernet" written above "Ethernet 3" took the adapter the second line was for.</summary>
	public double? BandwidthFor(string adapter)
	{
		if (Bandwidth is null || string.IsNullOrEmpty(adapter)) return null;
		double? best = null;
		var bestLength = 0;
		foreach (var (pattern, mbit) in Bandwidth)
		{
			if (string.IsNullOrWhiteSpace(pattern) || (!double.IsFinite(mbit) || mbit <= 0) || pattern.Length <= bestLength) continue;
			if (!adapter.Contains(pattern, StringComparison.OrdinalIgnoreCase)) continue;
			best = mbit;
			bestLength = pattern.Length;
		}
		return best;
	}
}

/// <summary>
/// Which sources may be opened at all. The only entry so far is the low-level sensor library:
/// it loads a ring-0 driver that Microsoft has block-listed, and a machine where nobody needs the
/// CPU package temperature or the NVMe wear figures has no reason to carry that surface at all.
/// </summary>
public sealed class SensorSettings
{
	/// <summary>
	/// False keeps LibreHardwareMonitor — and therefore WinRing0 — unopened. CPU temperature,
	/// motherboard fans and NVMe wear then have no source and their icons say so; everything
	/// else, disk temperatures included, works exactly as before.
	/// </summary>
	public bool UseSensorDriver { get; set; } = true;
}

/// <summary>External tools. Empty means "the copy next to TrayMon.exe", which is the normal case.</summary>
public sealed class ToolSettings
{
	/// <summary>Full path to smartctl.exe. README calls it an optional external tool, so where
	/// it lives should not be hard-wired to the install folder. A relative value is resolved
	/// against the program folder, never against the working directory: under the logon task
	/// that directory is %SystemRoot%\System32, and this process holds an elevated token.</summary>
	public string Smartctl { get; set; }

	internal const string DefaultScan = "--scan-open -d csmi";

	private string _smartctlScan = DefaultScan;

	/// <summary>
	/// How to enumerate the disks behind the controller. CSMI covers Intel RST, which is what
	/// this was written for, but LSI and Adaptec want <c>-d megaraid,N</c> or <c>-d aacraid,...</c>
	/// — and that cannot be guessed, so it is a setting rather than a constant.
	/// </summary>
	public string SmartctlScan
	{
		get => _smartctlScan;
		set { if (!string.IsNullOrWhiteSpace(value)) _smartctlScan = value; }
	}

	/// <summary>
	/// Whether <see cref="SmartctlScan"/> is a scan and nothing else: <c>--scan</c> or
	/// <c>--scan-open</c>, with <c>-d TYPE</c> or <c>--device=TYPE</c>.
	/// </summary>
	/// <remarks>
	/// The text goes onto the command line of a process started with our token, after a path that
	/// is vetted for where it lives, not for what it is: <c>Tools.Smartctl</c> naming cmd.exe in
	/// System32 passes that check, and then this setting is the payload. The device names and types
	/// that come back from the scan were already refused when they could split the command line;
	/// what the user typed was not checked at all.
	/// </remarks>
	internal static bool ScanAllowed(string args)
	{
		var tokens = args.Split((char[])null, StringSplitOptions.RemoveEmptyEntries);
		var scan = false;
		for (var i = 0; i < tokens.Length; i++)
		{
			var token = tokens[i];
			if (token is "--scan" or "--scan-open") scan = true;
			else if (token == "-d" && i + 1 < tokens.Length && DeviceType(tokens[i + 1])) i++;
			else if (!(token.StartsWith("--device=", StringComparison.Ordinal) && DeviceType(token["--device=".Length..])))
				return false;
		}
		return scan;
	}

	/// <summary>"csmi", "megaraid,0", "aacraid,0,0,1", "sat+megaraid,2", "areca,1/2".</summary>
	private static bool DeviceType(string value) =>
		value.Length > 0 && char.IsAsciiLetterOrDigit(value[0]) &&
		value.All(c => char.IsAsciiLetterOrDigit(c) || c is ',' or '+' or '/' or '.' or '_' or '-');
}

/// <summary>
/// Optional CSV trail, off by default. Answers "why was the server slow last night", which
/// nothing else here can. The interval is floored at 30 s on purpose: writing every tick would
/// cost as much as the sensors themselves and break the whole point of the program.
/// </summary>
public sealed class LogSettings
{
	private int _everySeconds = 60;
	private int _maxMb = 32;
	internal bool InvalidInterval, InvalidSize;

	public bool Enabled { get; set; }

	public int EverySeconds
	{
		get => _everySeconds;
		set { if (value >= 30) _everySeconds = value; else InvalidInterval = true; }
	}

	/// <summary>Where to write; empty means TrayMon.csv next to the executable.</summary>
	public string Path { get; set; }

	/// <summary>
	/// Size at which the file is rolled over to <c>.1</c> and started again. A monitor that fills
	/// the disk it is watching is a special kind of useless, and seventeen rows every thirty
	/// seconds is about 40 MB a year — small, but unbounded is unbounded. 1-4096 MB.
	/// </summary>
	public int MaxMb
	{
		get => _maxMb;
		set { if (value is >= 1 and <= 4096) _maxMb = value; else InvalidSize = true; }
	}
}

/// <summary>
/// Settings file next to the executable. Written whenever something changes in the tray menu,
/// so it can also be edited by hand — but the program reads it only at startup and serialises
/// the whole object on the next change, so an edit made while TrayMon runs is overwritten
/// unless it is re-read first ("Перечитать настройки" in the menu).
/// </summary>
public sealed class Config : IGuidStore
{
	[JsonPropertyName("$schema")]
	public string SchemaReference { get; set; }

	// Lenient on the way in, strict on the way out. This file is one the README invites people
	// to edit by hand, and the strict defaults silently dropped whatever did not match exactly:
	// a lower-case "warn" was ignored and then erased by the next Save, and a trailing comma or
	// a // comment threw the whole file out and renamed it to .bad.
	//
	// Cyrillic is written as itself. The default encoder escapes everything outside Basic Latin, so
	// a caption typed into "Переименовать…" landed in the file as Пр… — the one setting
	// the user chose themselves was the one they could not read. The relaxed encoder is safe here:
	// the file never ends up inside HTML, and Create(BasicLatin, Cyrillic) would still have escaped
	// '+' and '&'.
	private static readonly JsonSerializerOptions JsonOptions = new()
	{
		WriteIndented = true,
		DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
		PropertyNameCaseInsensitive = true,
		ReadCommentHandling = JsonCommentHandling.Skip,
		AllowTrailingCommas = true,
		Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
	};

	private int _tickMs = 2000;

	/// <summary>
	/// How often everything is polled. Only upwards: the price of this program is proportional
	/// to this number, and letting it be lowered would turn the one measurement the project is
	/// built on into whatever the file happens to say. 2 s is the built-in rate; 5 or 10 s is
	/// for machines where even 0.5 % of a core is worth arguing about.
	/// </summary>
	public int TickMs
	{
		get => _tickMs;
		set { if (value is >= 2000 and <= 60000) _tickMs = value; else _invalidTick = true; }
	}

	public Dictionary<string, IconSettings> Icons { get; set; } = new();

	/// <summary>Window/menu palette; null follows system colours. High contrast always wins.</summary>
	public string Theme { get; set; }

	/// <summary>
	/// Which tray identity each source of a family was given: pool name → source key → GUID.
	/// Written by the program, not meant to be edited. It exists because the assignment used to
	/// live only in memory: after a restart with one device missing, the next device took its
	/// GUID — and with it the position in the tray and the visibility Windows remembers.
	/// </summary>
	public Dictionary<string, Dictionary<string, string>> Slots { get; set; } = new();

	public UpsSettings Ups { get; set; } = new();

	public NetSettings Net { get; set; } = new();

	public ToolSettings Tools { get; set; } = new();

	public LogSettings Log { get; set; } = new();

	public SensorSettings Sensors { get; set; } = new();

	[JsonIgnore]
	public static string Path => System.IO.Path.Combine(AppContext.BaseDirectory, "TrayMon.json");

	/// <summary>
	/// The file could not be read at all — everything is at its defaults. Kept strictly apart from
	/// <see cref="LoadNote"/>: this one makes the program refuse to apply a reload and announce
	/// that every colour, label and threshold has been lost, and saying that about a file whose
	/// only sin was one impossible number is both false and frightening.
	/// </summary>
	[JsonIgnore]
	public string LoadError { get; private set; }

	/// <summary>The file was read, but something in it had to be adjusted or ignored. Shown by
	/// <c>--once</c> and in the diagnostics window; never a dialog.</summary>
	[JsonIgnore]
	public string LoadNote => _skipped.Count + _warnings.Count == 0 ? null :
		(_skipped.Count == 0 ? "" : "файл прочитан, но непригодные значения пропущены (" +
			string.Join(", ", _skipped) + ") — остальные настройки взяты из файла") +
		(_warnings.Count == 0 ? "" : " Проверьте настройки: " + string.Join(", ", _warnings));

	private bool _invalidTick;
	private readonly List<string> _warnings = new();

	/// <summary>What was dropped, by <see cref="Validate"/> on reading and by
	/// <see cref="KeepInOrder"/> once the built-in half of a threshold pair is known.</summary>
	private readonly List<string> _skipped = new();
	private byte[] _fileVersion;
	private Dictionary<string, Dictionary<string, string>> _slotsAtRead = new();
	internal bool FromFile => _fileVersion is not null;
	internal Action BeforeReplace { get; set; }

	/// <summary>Write time of the file this object was read from, so an edit made behind our
	/// back can be noticed instead of being silently overwritten.</summary>
	[JsonIgnore]
	public DateTime Stamp { get; private set; }

	/// <summary>True when the file on disk has been edited since it was read.</summary>
	[JsonIgnore]
	public bool ChangedOnDisk
	{
		get
		{
			try { return File.Exists(Path) ? File.GetLastWriteTimeUtc(Path) != Stamp : FromFile; }
			catch (Exception) { return false; }
		}
	}

	/// <summary>
	/// True when the file on disk has to be read before anything is written over it: it was edited
	/// since it was read, or it was never read at all — it failed to load and is still there.
	/// </summary>
	/// <remarks>
	/// <see cref="ChangedOnDisk"/> alone missed the second case. A file that failed to load and
	/// stayed in place (a <c>.bad</c> already existed, the error was not one of JSON, the move
	/// aside failed) carries its own write time in <see cref="Stamp"/>, so it did not count as
	/// changed — and the first scheduled save wrote the defaults over the only copy of somebody's
	/// settings, while the dialog on the second tick was still telling them the file was untouched.
	/// </remarks>
	[JsonIgnore]
	public bool MustReadBeforeWrite => ChangedOnDisk || (LoadError is not null && File.Exists(Path));

	internal bool ContentChanged() => !SameVersion(_fileVersion, FileVersion(Path));

	private static byte[] Hash(byte[] bytes) => System.Security.Cryptography.SHA256.HashData(bytes);
	private static bool SameVersion(byte[] a, byte[] b) => a == b || (a is not null && b is not null && a.AsSpan().SequenceEqual(b));
	private static byte[] FileVersion(string file)
	{
		try { return Hash(File.ReadAllBytes(file)); }
		catch (FileNotFoundException) { return null; }
	}

	/// <summary>
	/// Reads the file at startup, and moves an unreadable one aside so the next Save does not
	/// overwrite a file somebody spent an evening on.
	/// </summary>
	public static Config Load() => Read(recover: true);

	/// <summary>
	/// Reads the file without touching anything on disk. This is what the watcher and
	/// "Перечитать настройки" use: the recovery path renames the file being edited, and a
	/// half-written intermediate save — an editor writes in more than one step — is not a reason
	/// to take somebody's settings file away from them and delete the previous backup on the way.
	/// </summary>
	public static Config Read() => Read(recover: false);

	private static Config Read(bool recover)
	{
		try
		{
			if (File.Exists(Path))
			{
				// The stamp before the text, not after it. A save that lands while the file is being
				// read and parsed is then newer than the stamp and gets read again; taken afterwards,
				// the stamp was that save's own write time, the edit counted as already seen, and the
				// next Save went over it — the loss the stamp is there to prevent.
				var stamp = File.GetLastWriteTimeUtc(Path);
				var bytes = File.ReadAllBytes(Path);
				using var reader = new StreamReader(new MemoryStream(bytes));
				var config = JsonSerializer.Deserialize<Config>(reader.ReadToEnd(), JsonOptions) ?? new Config();
				config._fileVersion = Hash(bytes);
				// Any of these can be an explicit null in a hand-edited file, and a null Icons
				// used to take the program down on the first tick rather than at load time.
				config.Icons ??= new Dictionary<string, IconSettings>();
				config.Slots ??= new Dictionary<string, Dictionary<string, string>>();
				config.Ups ??= new UpsSettings();
				config.Net ??= new NetSettings();
				config.Tools ??= new ToolSettings();
				config.Log ??= new LogSettings();
				config.Sensors ??= new SensorSettings();
				foreach (var key in config.Icons.Where(p => p.Value is null).Select(p => p.Key).ToList())
					config.Icons[key] = new IconSettings();
				foreach (var key in config.Slots.Where(p => p.Value is null).Select(p => p.Key).ToList())
					config.Slots[key] = new Dictionary<string, string>(StringComparer.Ordinal);
				config.Validate();
				config.SnapshotSlots();
				config.Stamp = stamp;
				return config;
			}
		}
		catch (JsonException ex)
		{
			// A broken file must not keep the program from starting — but it must not be thrown
			// away in silence either: the first change from the menu would overwrite hand-made
			// colours, labels and the UPS address with defaults, with nothing said about it.
			return Stamped(new Config { LoadError = recover ? Keep(ex) : Describe(ex) + " — файл не тронут" });
		}
		catch (Exception ex)
		{
			// Everything that is not "the JSON is wrong" is transient: the file open in an editor,
			// an antivirus or OneDrive holding it for a moment. Renaming a perfectly good file to
			// .bad because a read collided with a scanner is how settings disappear for good —
			// the second such collision deleted the previous .bad on the way past.
			// "Defaults in use" only on the start-up path: a re-read that fails is never adopted —
			// every caller keeps the settings it has — and its message is shown to the user as is.
			return Stamped(new Config { LoadError = Describe(ex) + (recover
				? " — файл не тронут, настройки взяты по умолчанию"
				: " — файл не тронут") });
		}
		return new Config();
	}

	/// <summary>
	/// Puts the write time of the file we failed to read onto the object we are returning instead,
	/// so <see cref="ChangedOnDisk"/> keeps meaning "edited since we looked" rather than "we never
	/// managed to look". Without it a broken — or briefly locked — file reported itself as edited
	/// for the rest of the session: the diagnostics window said so with nobody having touched it,
	/// and every menu click re-read the file before saving.
	/// </summary>
	private static Config Stamped(Config config)
	{
		// A missing stamp is only a nuisance; failing the load over one would be worse.
		try { if (File.Exists(Path)) config.Stamp = File.GetLastWriteTimeUtc(Path); }
		catch (Exception) { /* leave it at default — ChangedOnDisk then errs towards re-reading */ }
		return config;
	}

	private static string Describe(Exception ex) => ex.GetType().Name + ": " + ex.Message;

	/// <summary>
	/// Drops the values that would break the program rather than configure it, and says which.
	/// The same rules the threshold dialog applies, because a hand-edited file reaches exactly
	/// the same places: a number outside 0…1e6 — an overflowing <c>1e400</c> included, which the
	/// reader turns into an infinity — and a pair with the red threshold below the yellow one,
	/// which painted a red plate while the summary icon refused to score it at all.
	/// </summary>
	/// <remarks>
	/// <c>NaN</c> and <c>Infinity</c>, as a literal or as a string, never get this far: the strict
	/// number handling of System.Text.Json refuses them, and the file is then not read at all —
	/// <see cref="LoadError"/>, and on start-up a <c>.bad</c>.
	/// </remarks>
	internal static bool Unreachable(string id, double? warn, double? crit) =>
		(warn > 100 || crit > 100) &&
		(id is "cpu" or "ram" || id.StartsWith("free.", StringComparison.Ordinal) ||
		 id.StartsWith("vram.", StringComparison.Ordinal) ||
		 (id.StartsWith("gpu.", StringComparison.Ordinal) && !id.StartsWith("gpu.temp.", StringComparison.Ordinal)));

	internal static bool ValidColor(string hex) =>
		hex is { Length: 7 } && hex[0] == '#' && hex.Skip(1).All(char.IsAsciiHexDigit);

	internal static string ResolvePath(string value, string fallback)
	{
		var path = string.IsNullOrWhiteSpace(value) ? fallback : value.Trim();
		if (System.IO.Path.IsPathRooted(path) && !System.IO.Path.IsPathFullyQualified(path))
			throw new JsonException("Укажите полный путь или путь относительно папки программы.");
		return System.IO.Path.GetFullPath(path, AppContext.BaseDirectory);
	}

	private void Validate()
	{
		ResolvePath(Tools.Smartctl, "smartctl.exe");
		ResolvePath(Log.Path, "TrayMon.csv");
		if (Slots.Values.Any(pool => pool.Values.Any(value => value is null)))
			throw new JsonException("Slots: ожидался строковый GUID.");
		if (Theme is not (null or "light" or "dark")) { _skipped.Add("Theme"); Theme = null; }
		if (_invalidTick) _skipped.Add($"TickMs → {TickMs}");
		if (Ups.InvalidPort) _skipped.Add($"Ups.Port → {Ups.Port}");
		if (Ups.InvalidTimeout) _skipped.Add($"Ups.TimeoutMs → {Ups.TimeoutMs}");
		if (Log.InvalidInterval) _skipped.Add($"Log.EverySeconds → {Log.EverySeconds}");
		if (Log.InvalidSize) _skipped.Add($"Log.MaxMb → {Log.MaxMb}");
		foreach (var (id, s) in Icons)
		{
			if (s is null) continue;
			if (s.Ink is not (null or "light" or "dark")) { _skipped.Add(id + ".Ink"); s.Ink = null; }
			if (s.Stall is not (null or "alarm" or "zero-ok" or "off")) { _skipped.Add(id + ".Stall"); s.Stall = null; }
			if (s.Color is not null && !ValidColor(s.Color)) { _skipped.Add(id + ".Color"); s.Color = null; }

			// The old spelling of "highlight off": before Alerts existed, the menu wrote the
			// unreachable constant into both thresholds, and files written by those versions still
			// carry it. It is not a broken value — it is an instruction, and throwing it away
			// switched the highlight back *on* for icons somebody had deliberately silenced.
			if (s.Warn == Alarm.Never && s.Crit == Alarm.Never)
			{
				s.Alerts ??= false;
				s.Warn = null;
				s.Crit = null;
				_dirty = true;   // rewrite the file in the current spelling when it is next saved
			}

			var limit = id is "ups" or "battery" ? 100 : 1e6;
			if (!Sane(s.Warn, limit) || !Sane(s.Crit, limit) || (s.Warn.HasValue && s.Crit.HasValue && s.Warn >= s.Crit))
			{
				if (s.Warn.HasValue || s.Crit.HasValue) _skipped.Add(id + ": пороги");
				s.Warn = null;
				s.Crit = null;
			}
			if (Unreachable(id, s.Warn, s.Crit)) _warnings.Add(id + " — порог выше 100 % недостижим");
			if (!Sane(s.WarnGb) || !Sane(s.CritGb) || (s.WarnGb.HasValue && s.CritGb.HasValue && s.WarnGb <= s.CritGb))
			{
				// Gigabytes left, so the red threshold is the *lower* number here.
				if (s.WarnGb.HasValue || s.CritGb.HasValue) _skipped.Add(id + ": пороги в ГБ");
				s.WarnGb = null;
				s.CritGb = null;
			}
		}

		if (Net.Bandwidth is { } bandwidth)
		{
			foreach (var invalid in bandwidth.Where(p => !double.IsFinite(p.Value) || p.Value <= 0).ToArray())
			{
				bandwidth.Remove(invalid.Key);
				_skipped.Add("Net.Bandwidth." + invalid.Key);
			}
		}

		if (Tools is not null && !ToolSettings.ScanAllowed(Tools.SmartctlScan))
		{
			_skipped.Add("Tools.SmartctlScan");
			Tools.SmartctlScan = ToolSettings.DefaultScan;
			_dirty = true;
		}
	}

	/// <summary>
	/// Drops this icon's thresholds when, together with the built-in ones they are paired with,
	/// they are upside down — and says so in <see cref="LoadNote"/>.
	/// </summary>
	/// <remarks>
	/// <see cref="Validate"/> can only judge a pair when the file carries both halves, and the
	/// built-in half is known only to the caller. A lone <c>"Crit": 50</c> on a RAID disk, whose
	/// built-in yellow is 55, passed it: <see cref="Alarm.LevelOf"/> then called every reading
	/// normal — a disk failing its SMART verdict included — with no note anywhere.
	/// </remarks>
	/// <param name="warn">The yellow threshold this icon has when the user sets none.</param>
	/// <param name="crit">The red one.</param>
	/// <returns>False when something was dropped.</returns>
	public bool KeepInOrder(string id, double warn, double crit)
	{
		if (!Icons.TryGetValue(id, out var s) || (s.Warn is null && s.Crit is null)) return true;
		if ((s.Warn ?? warn) < (s.Crit ?? crit)) return true;
		s.Warn = null;
		s.Crit = null;
		var note = id + ": пороги";
		if (!_skipped.Contains(note)) _skipped.Add(note);
		return false;
	}

	/// <summary>
	/// Adds the identities handed out in memory that this file does not contradict: a key the
	/// file does not know, holding a GUID nobody in the file is remembered by.
	/// </summary>
	/// <remarks>
	/// For a process that started on defaults because the file could not be read: its pools handed
	/// identities out in the order the sources happened to answer, with no history behind them. Taking
	/// that table over a file restored afterwards — which is what a reload otherwise does — threw the
	/// real history away at the first save, and two sources of one pool kept each other's GUID, with
	/// the tray position and visibility that go with it.
	/// </remarks>
	private void SnapshotSlots() =>
		_slotsAtRead = Slots.ToDictionary(p => p.Key, p => new Dictionary<string, string>(p.Value));

	internal void MergeSlotsFrom(Config previous)
	{
		foreach (var (pool, baseline) in previous._slotsAtRead)
		{
			var memory = previous.Pool(pool, create: false);
			var disk = Pool(pool, create: false);
			if (disk is null) continue;
			foreach (var (key, oldGuid) in baseline)
			{
				if (memory?.ContainsKey(key) == true) continue;
				if (disk.TryGetValue(key, out var current) && string.Equals(oldGuid, current, StringComparison.OrdinalIgnoreCase))
					((IGuidStore)this).Remove(pool, key);
			}
		}

		// Replaying unchanged rows would restore an assignment a different process released.
		foreach (var (pool, table) in previous.Slots)
		{
			var baseline = previous._slotsAtRead.GetValueOrDefault(pool);
			foreach (var (key, guid) in table)
			{
				if (baseline?.GetValueOrDefault(key) == guid) continue;
				var known = Pool(pool, create: false);
				if (known is not null && (known.ContainsKey(key) ||
					known.Values.Contains(guid, StringComparer.OrdinalIgnoreCase))) continue;
				Pool(pool, create: true)[key] = guid;
				_dirty = true;
			}
		}
	}

	internal void AddSlotsFrom(Dictionary<string, Dictionary<string, string>> memory)
	{
		foreach (var (pool, table) in memory)
		{
			foreach (var (key, text) in table)
			{
				var known = Pool(pool, create: false);
				if (known is not null &&
					(known.ContainsKey(key) ||
					 known.Values.Any(v => string.Equals(v, text, StringComparison.OrdinalIgnoreCase))))
					continue;
				Pool(pool, create: true)[key] = text;
				_dirty = true;
			}
		}
	}

	/// <summary>A threshold has to be a finite number in a range a metric can reach.</summary>
	internal static bool Sane(double? value, double maximum = 1e6) =>
		!value.HasValue || (double.IsFinite(value.Value) && value.Value >= 0 && value.Value <= maximum);

	/// <summary>Moves an unreadable file aside so the user still has it, and says where it went.</summary>
	private static string Keep(Exception ex)
	{
		var message = Describe(ex);
		try
		{
			var bad = Path + ".bad";
			// The previous backup is not overwritten. It used to be deleted first, so two bad
			// saves in a row — which is what happens while somebody is learning the format —
			// left nothing but the second broken file.
			if (File.Exists(bad))
				return message + " — предыдущая копия TrayMon.json.bad сохранена, файл оставлен на месте";
			File.Move(Path, bad);
			return message + " — файл сохранён как TrayMon.json.bad, настройки взяты по умолчанию";
		}
		catch (Exception)
		{
			return message + " — настройки взяты по умолчанию";
		}
	}

	public bool Save() => Save(out _);

	/// <summary>
	/// Writes through a temporary file: this program runs on machines that lose power (that is
	/// what the UPS icon is for), and WriteAllText truncates before it writes, so a cut at the
	/// wrong moment used to leave half a JSON file and lose every setting.
	///
	/// The temporary file is flushed all the way to the device before the rename. NTFS journals
	/// metadata, so the rename can reach the disk while the bytes it points at are still in the
	/// cache — which is the same half-written file the temporary was there to prevent.
	/// </summary>
public bool Save(out string error) => Save(out error, out _);

	internal bool Save(out string error, out bool changed)
	{
		error = null;
		changed = false;
		var suffix = Guid.NewGuid().ToString("N");
		var temp = Path + "." + suffix + ".tmp";
		var displaced = Path + "." + suffix + ".conflict";
		try
		{
			var pathId = Convert.ToHexString(Hash(System.Text.Encoding.UTF8.GetBytes(Path.ToUpperInvariant())));
			using var mutex = new Mutex(false, @"Global\TrayMon.Settings." + pathId);
			var locked = false;
			try
			{
				try { locked = mutex.WaitOne(TimeSpan.FromSeconds(1)); }
				catch (AbandonedMutexException) { locked = true; }
				if (!locked) throw new IOException("другая копия монитора сохраняет настройки");
				var bytes = System.Text.Encoding.UTF8.GetBytes(JsonSerializer.Serialize(this, JsonOptions));
				using (var stream = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None,
												   4096, FileOptions.WriteThrough))
				{
					stream.Write(bytes);
					stream.Flush(flushToDisk: true);
				}
				var version = FileVersion(Path);
				if (!SameVersion(_fileVersion, version) && !(version is null && !File.Exists(Path)))
				{
					changed = true;
					error = "TrayMon.json изменился во время сохранения";
					return false;
				}

				// Record our temporary file's stamp, even if an editor saves again immediately.
				var stamp = File.GetLastWriteTimeUtc(temp);
				var written = Hash(bytes);
				BeforeReplace?.Invoke();
				if (version is null)
				{
					try { File.Move(temp, Path); }
					catch (IOException) when (File.Exists(Path))
					{
						changed = true;
						error = "TrayMon.json создан во время сохранения";
						return false;
					}
				}
				else
				{
					File.Replace(temp, Path, displaced);
					// Windows has no content-conditional replace. Keep the actual displaced file
					// if a writer slipped in between our comparison and the atomic replacement.
					if (!SameVersion(version, FileVersion(displaced)))
					{
						error = "параллельная версия настроек сохранена в " + System.IO.Path.GetFileName(displaced);
						if (SameVersion(written, FileVersion(Path)))
						{
							var rollback = Path + "." + suffix + ".rollback";
							File.Replace(displaced, Path, rollback);
							if (SameVersion(written, FileVersion(rollback)))
							{
								RemoveBackup(rollback);
								changed = true;
								error = "TrayMon.json изменился во время сохранения";
							}
							else error = "ещё одна параллельная версия сохранена в " + System.IO.Path.GetFileName(rollback);
						}
						return false;
					}
					RemoveBackup(displaced);
				}
				_fileVersion = written;
				SnapshotSlots();
				Stamp = stamp;
				return true;
			}
			finally { if (locked) mutex.ReleaseMutex(); }
		}
		catch (Exception ex)
		{
			error = ex.Message;
			if (File.Exists(displaced)) error += "; предыдущий файл: " + System.IO.Path.GetFileName(displaced);
			return false;
		}
		finally
		{
			try { File.Delete(temp); } catch (Exception) { /* The original is still at its own path or in the backup. */ }
		}
	}

	// Replacement already committed. A locked backup cannot undo it.
	private static void RemoveBackup(string path)
	{
		try { File.Delete(path); }
		catch (IOException) { }
		catch (UnauthorizedAccessException) { }
	}

	/// <summary>Settings of an icon, without creating an entry for it. For reading only.</summary>
	public IconSettings Get(string id) => Icons.TryGetValue(id, out var s) ? s : IconSettings.Default;

	/// <summary>Settings of an icon, creating the entry so it can be written to and saved.</summary>
	public IconSettings For(string id)
	{
		if (!Icons.TryGetValue(id, out var s)) Icons[id] = s = new IconSettings();
		return s;
	}

	/// <summary>Drops the entry once it holds nothing but defaults, so the file stays readable.</summary>
	public void Tidy(string id)
	{
		if (!Icons.TryGetValue(id, out var s)) return;
		if (id == "cpu.temp" && s.Enabled) return;   // explicit visibility survives a disabled driver
		if (s.Enabled && s.Color is null && s.Label is null && s.Ink is null && s.Warn is null &&
			s.Crit is null && s.Alerts is null && s.NotifyOnCritical is null && s.Required is null &&
			s.Stall is null && s.WarnGb is null && s.CritGb is null)
			Icons.Remove(id);
	}

	/// <summary>
	/// Carries a settings entry over to a new id. Ids are derived from the hardware, and two of
	/// them had to change to become stable — the card index moved when a card was added, and a fan
	/// key flipped between <c>Fan #1</c> and <c>chip/Fan #1</c> as a second chip appeared and went.
	/// A rename without migration silently discards somebody's colour, caption and thresholds.
	/// </summary>
	/// <returns>True when something was actually moved.</returns>
	public bool Rename(string from, string to)
	{
		if (string.Equals(from, to, StringComparison.Ordinal)) return false;
		if (!Icons.TryGetValue(from, out var s) || Icons.ContainsKey(to)) return false;
		Icons.Remove(from);
		Icons[to] = s;
		_dirty = true;
		return true;
	}

	// ---- IGuidStore: which tray identity each source of a family holds ----

	private Dictionary<string, string> Pool(string pool, bool create)
	{
		if (Slots.TryGetValue(pool, out var known)) return known;
		if (!create) return null;
		return Slots[pool] = new Dictionary<string, string>(StringComparer.Ordinal);
	}

	bool IGuidStore.TryGet(string pool, string key, out Guid guid)
	{
		guid = Guid.Empty;
		var table = Pool(pool, create: false);
		return table is not null && table.TryGetValue(key, out var text) && Guid.TryParse(text, out guid);
	}

	string IGuidStore.OwnerOf(string pool, Guid guid)
	{
		var table = Pool(pool, create: false);
		if (table is null) return null;
		foreach (var (key, text) in table)
			if (Guid.TryParse(text, out var known) && known == guid) return key;
		return null;
	}

	void IGuidStore.Set(string pool, string key, Guid guid)
	{
		var table = Pool(pool, create: true);
		if (table.TryGetValue(key, out var was) && string.Equals(was, guid.ToString(), StringComparison.OrdinalIgnoreCase))
			return;
		table[key] = guid.ToString();
		_dirty = true;
	}

	void IGuidStore.Remove(string pool, string key)
	{
		var table = Pool(pool, create: false);
		if (table is null || !table.Remove(key)) return;
		if (table.Count == 0) Slots.Remove(pool);   // an empty section is noise in a file people read
		_dirty = true;
	}

	private bool _dirty;

	/// <summary>
	/// True once since the last call: this object differs from the file — a pool has handed out or
	/// given back an identity, or a setting written in an older spelling has been migrated.
	/// Reported rather than saved on the spot; the caller owns when the disk is touched, and a
	/// settings file is the one thing here that writes on a schedule.
	/// </summary>
	public bool TakeDirty()
	{
		var changed = _dirty;
		_dirty = false;
		return changed;
	}
}
