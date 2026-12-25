using System.Runtime.InteropServices;
using System.Text;
using LibreHardwareMonitor.Hardware;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.System32)]

namespace TrayMon;

/// <summary>One video card, as NVML reports it.</summary>
public sealed record GpuReading(
	int Index, string Name, double? Load, double? Temp,
	double? FanRpm, double? FanDuty, double? MemLoad, double MemUsedGb, double MemTotalGb)
{
	/// <summary>
	/// Stable identity of this card: the tail of its NVML UUID, or the enumeration index when the
	/// driver does not give one. The index alone moved when a card was added, removed or swapped,
	/// and the settings — colour, caption, thresholds — then belonged to a different card.
	/// </summary>
	public string Key { get; init; }

	/// <summary>
	/// NVML return code of each value that did not come back, zero when it did. A card answering
	/// memory and temperature but not utilization counts as answering, and the error text the
	/// sensor keeps is cleared on such a poll — so the grey load icon used to blame a missing
	/// NVIDIA driver while the VRAM and temperature icons of the same card were reading fine.
	/// </summary>
	public int LoadCode { get; init; }

	public int MemCode { get; init; }

	public int TempCode { get; init; }

	/// <summary>At least one channel has zero RPM and its own nonzero duty request.</summary>
	public bool DrivenFanStopped { get; init; }
	public (double? Rpm, double? Duty)[] FanChannels { get; init; }
}

/// <summary>
/// One disk behind a RAID controller. The temperature is optional: a disk that answers
/// <c>smart_status.passed = false</c> without a temperature was dropped from the list entirely,
/// so the one answer that matters most produced no icon and no alarm at all.
/// </summary>
public sealed record RaidDisk(string Name, double? Temp, string Serial, string Health)
{
	/// <summary>
	/// The disk is spun down and was left so: smartctl stops at the power check, before it has
	/// read anything, so the name, serial and health are those of its last answer awake.
	/// </summary>
	public bool Asleep { get; init; }
	internal string Port { get; init; }
	internal bool ConflictingHealth { get; init; }
	internal DateTime? HealthAt { get; init; }
	internal bool PreviousHealth { get; init; }
	internal string SourceKey => string.IsNullOrWhiteSpace(Serial) ? "@port/" + Port :
		Serial.StartsWith('@') ? "@" + Serial : Serial;
}

/// <summary>
/// One directly attached disk: temperature, and the NVMe wear figures when the sensor library
/// could read them. A disk that is running out of spare blocks matters more than a warm one —
/// the same argument that already put the SMART verdict on the RAID icons.
/// </summary>
public sealed record DiskReading(string Name, double Temp, double? WearPercent, double? SparePercent)
{
	internal static string ModelName(string name)
	{
		name = name.Trim();
		return name.StartsWith("NVMe ", StringComparison.OrdinalIgnoreCase) ? name[5..].Trim() : name;
	}

	/// <summary>
	/// Serial number, where the storage driver supplied one. Together with the model it forms
	/// the icon key; an ordinal alone cannot identify an owner when another disk disappears.
	/// </summary>
	public string Serial { get; init; }

	/// <summary>Wear or spare capacity past the point where the drive is expected to fail.</summary>
	public bool Worn => WearPercent >= 95 || SparePercent is >= 0 and < 10;

	/// <summary>The drive's own warning and critical temperature, when it reports a sane pair.
	/// See <see cref="StorageTemperature.Limits"/>.</summary>
	public (double Warn, double Crit)? Limits { get; init; }
}

/// <summary>Battery of a laptop or tablet, as Windows reports it.</summary>
public sealed class BatteryReading
{
	public double? Charge;         // % of capacity; null when Windows answers 255, "not known"
	/// <summary>Mains unplugged. Null when Windows answers <c>ACLineStatus = 255</c>: that is
	/// "not known", and reporting it as mains power is the same mistake
	/// <see cref="UpsReading.OnBattery"/> exists to avoid — a green plate over a state nobody
	/// measured.</summary>
	public bool? OnBattery;
	public double? MinutesLeft;    // null when Windows will not estimate
}

/// <summary>
/// CPU temperature and fan speeds — everything that comes from the sensor library. Published as
/// one object rather than as separate fields because it is filled on a background thread: a
/// <c>double?</c> is sixteen bytes and its write is not atomic, so a reader could otherwise see
/// the "has value" half of one poll and the number of the previous one.
/// </summary>
public sealed class SlowReading
{
	public static readonly SlowReading Empty = new();

	public double? CpuTemp;
	public string CpuPackage;
	public List<FanReading> Fans = new();
}

/// <summary>
/// One fan header. <paramref name="Chip"/> is the SuperIO chip that reported it: boards with two
/// of them (a Nuvoton next to an ITE, common on ASUS and Supermicro) hand back two sensors both
/// called "Fan #1", and a lookup by name alone found whichever came first.
/// </summary>
public sealed record FanReading(string Chip, string Name, double Rpm, double? Duty);

/// <summary>
/// One answer from the UPS. Same reason as <see cref="SlowReading"/>: the charge and the
/// "on battery" flag are read together and must come from the same round trip, or a red plate
/// appears next to a full battery that was never reported.
/// </summary>
public sealed class UpsReading
{
	/// <summary>The agent has not answered — everything is unknown, including whether the UPS
	/// is on battery. Never claim "on line" from a missing answer.</summary>
	public static readonly UpsReading Silent = new();

	public bool Answered;
	internal string[] MissingFields = Array.Empty<string>();
	public double? Charge;         // % of battery capacity
	public double? RunTimeMin;     // minutes left on battery
	public double? Load;           // % of the rated load of the UPS
	public bool? NeedsNewBattery;

	/// <summary>Raw upsBasicOutputStatus; null when the agent did not carry the OID.</summary>
	public int? Status;

	/// <summary>
	/// Running on battery because the mains is gone. Only 3 (onBattery) means that; 1 (unknown)
	/// means nothing is known and must not be reported as mains power. Everything that was not 3
	/// used to read as "on line", which turned a UPS in hardware-failure bypass — and one that
	/// answered "unknown" — into a green plate.
	/// </summary>
	/// <remarks>
	/// 15 (onBatteryTest) is not an outage. The load is on the battery by design, a self-test only
	/// runs with the mains present, and PowerChute schedules one every couple of weeks: counting it
	/// sent "ИБП перешёл на батарею" with an Error event into the log a server's monitoring reads,
	/// and "Питание от сети восстановлено" one poll later, for a mains that had never gone.
	/// </remarks>
	public bool? OnBattery => Status switch { 3 => true, 2 or 4 or 6 or 9 or 10 or 12 or 13 or 14 or 15 or 16 or 17 => false, _ => null };

	/// <summary>One of the explicit PowerNet bypass states that raises a bypass event.</summary>
	public bool? Bypass => Status switch { 6 or 9 or 10 or 16 or 17 => true, >= 2 and <= 17 => false, _ => null };

	/// <summary>
	/// Output states that warrant a yellow plate. In eco mode (13), utility power goes directly
	/// to the load and some models can briefly interrupt output while transferring to battery.
	/// </summary>
	public bool Degraded => Status is 4 or 6 or 7 or 8 or 9 or 10 or 12 or 13 or 16 or 17;

	/// <summary>What the status code means, for the tooltip.</summary>
	public string StatusText => Status switch
	{
		2 => "от сети",
		3 => "от батареи",
		4 => "от сети, AVR повышает напряжение",
		5 => "спящий режим по таймеру",
		6 => "программный байпас",
		7 => "выход выключен",
		8 => "перезагрузка",
		9 => "переключён на байпас",
		10 => "байпас из-за отказа оборудования",
		11 => "сон до восстановления питания",
		12 => "от сети, AVR понижает напряжение",
		13 => "эко-режим",
		14 => "горячий резерв",
		15 => "тест батареи",
		16 => "аварийный статический байпас",
		17 => "резерв статического байпаса",
		null or 1 => "состояние неизвестно",
		_ => "состояние " + Status.Value.ToString(System.Globalization.CultureInfo.InvariantCulture),
	};
}

/// <summary>One reading of everything TrayMon shows. Null means "source unavailable".</summary>
public sealed class Readings
{
	// ---- filled on the UI thread ----
	public double? CpuLoad;        // % of all logical processors
	public double? MemLoad;        // %
	public double MemUsedGb;
	public double MemTotalGb;
	public double? CommitUsedGb;   // commit charge, for the RAM tooltip
	public double CommitTotalGb;
	public double? UptimeHours;
	public BatteryReading Battery; // null on a machine without one
	public List<GpuReading> Gpus = new();

	// One entry per physical adapter that is up: throughput in MB/s and its link speed.
	public List<(string Name, double? InMb, double? OutMb, double LinkMb)> Nets = new();
	public List<(string Name, double? ReadMb, double? WriteMb)> Volumes = new();

	// ---- published from background tasks: one reference each, always replaced whole ----
	// volatile, and every reader takes a local copy before using it: reading the field twice
	// (once for Count, once for the indexer) is how a shrinking list throws IndexOutOfRange.
	public volatile List<(string Name, double Mb)> TopIo = new();
	public volatile List<(string Name, double FreeGb, double TotalGb)> Space = new();
	public volatile SlowReading Slow = SlowReading.Empty;
	public volatile List<DiskReading> Disks = new();
	public volatile List<RaidDisk> RaidDisks = new();
	public volatile UpsReading Ups = UpsReading.Silent;

	// When each of those was actually measured (Environment.TickCount64; 0 = never). Without them
	// a hung reader looked perfectly fresh: the UI thread re-marked its icons as seen on every tick
	// from the last cached snapshot, and the flag that keeps a slow read from overlapping itself is
	// exactly what stops a new attempt being made. Written with Volatile.Write from the pool
	// threads and read with Volatile.Read on the UI thread; a long is written atomically on x64,
	// and the pairing with the snapshot above is what matters.
	/// <summary>When the GPU and the wildcard PDH arrays were last read. They are read on the UI
	/// thread but not on every tick, so without a stamp the same cached number was added to the
	/// five-minute window two or three times over.</summary>
	public long GpusAt;

	public bool IoCollectFailed;
	public long IoAt;

	public long SlowAt;
	public long DisksAt;
	public long RaidAt;
	public long UpsAt;
	public long SpaceAt;
	public long TopIoAt;
}

/// <summary>Physical memory via GlobalMemoryStatusEx — a single syscall, no counters involved.</summary>
public static class MemorySensor
{
	// A struct rather than a class: this runs every two seconds, and a class meant a heap
	// allocation plus a Marshal.SizeOf call per tick for eight fields that never move.
	[StructLayout(LayoutKind.Sequential)]
	private struct MemoryStatusEx
	{
		public uint dwLength;
		public uint dwMemoryLoad;
		public ulong ullTotalPhys;
		public ulong ullAvailPhys;
		public ulong ullTotalPageFile;
		public ulong ullAvailPageFile;
		public ulong ullTotalVirtual;
		public ulong ullAvailVirtual;
		public ulong ullAvailExtendedVirtual;
	}

	private static readonly uint StructSize = (uint)Marshal.SizeOf<MemoryStatusEx>();

	[DllImport("kernel32.dll", SetLastError = true)]
	[return: MarshalAs(UnmanagedType.Bool)]
	private static extern bool GlobalMemoryStatusEx(ref MemoryStatusEx buffer);

	public static void Read(Readings r)
	{
		var m = new MemoryStatusEx { dwLength = StructSize };
		if (!GlobalMemoryStatusEx(ref m))
		{
			// No value is what "this source is not answering" means, and the slot must go grey.
			// Leaving the previous numbers in place kept the icon alive and coloured on data
			// nobody had measured — the one failure mode this program is written to avoid.
			// These two are enough: the gigabyte fields are only ever read behind them — ShowCore
			// records no value without MemLoad, and Show() leaves a slot Fade() owns alone.
			r.MemLoad = null;
			r.CommitUsedGb = null;
			return;
		}
		const double gb = 1024.0 * 1024 * 1024;
		r.MemTotalGb = m.ullTotalPhys / gb;
		r.MemUsedGb = (m.ullTotalPhys - m.ullAvailPhys) / gb;
		r.MemLoad = m.dwMemoryLoad;
		// Commit charge comes out of the same call, and it answers the question physical use
		// cannot: why the machine is swapping while RAM sits at 60 %.
		r.CommitUsedGb = (m.ullTotalPageFile - m.ullAvailPageFile) / gb;
		r.CommitTotalGb = m.ullTotalPageFile / gb;
	}
}

/// <summary>
/// Laptop or tablet battery, straight out of GetSystemPowerStatus — one syscall, no counters,
/// no driver. A UPS on a serial port needs the whole SNMP path in <see cref="UpsSensor"/>;
/// a battery Windows itself knows about does not.
/// </summary>
public static class BatterySensor
{
	[StructLayout(LayoutKind.Sequential)]
	private struct SystemPowerStatus
	{
		public byte ACLineStatus;      // 0 offline, 1 online, 255 unknown
		public byte BatteryFlag;       // 128 = no system battery, 255 = unknown
		public byte BatteryLifePercent;
		public byte SystemStatusFlag;
		public int BatteryLifeTime;    // seconds left, -1 when unknown
		public int BatteryFullLifeTime;
	}

	[DllImport("kernel32.dll", SetLastError = true)]
	[return: MarshalAs(UnmanagedType.Bool)]
	private static extern bool GetSystemPowerStatus(out SystemPowerStatus status);

	private const byte NoBattery = 128;
	private const byte UnknownFlag = 255;

	public static void Read(Readings r)
	{
		// No battery at all only when Windows says so, or when it knows neither the flag nor the
		// charge — which is how some machines without one answer, and a battery icon there would be
		// a permanent grey dash for hardware that does not exist.
		if (!GetSystemPowerStatus(out var s) || s.BatteryFlag == NoBattery ||
			(s.BatteryFlag == UnknownFlag && s.BatteryLifePercent > 100))
		{
			r.Battery = null;
			return;
		}
		r.Battery = new BatteryReading
		{
			// A battery that is there but cannot say its charge right now is a grey icon saying
			// so. Dropping the whole reading made it "Windows reports no battery" in the tooltip,
			// and a charge unknown from the start meant no icon at all.
			Charge = s.BatteryLifePercent <= 100 ? s.BatteryLifePercent : null,
			OnBattery = s.ACLineStatus switch { 0 => true, 1 => false, _ => null },
			MinutesLeft = s.BatteryLifeTime >= 0 ? s.BatteryLifeTime / 60.0 : null,
		};
	}
}

/// <summary>
/// Free space per lettered volume. The commonest real failure on a server — a full C: — and
/// the cheapest thing here to ask about: one syscall per volume, and the answer changes so
/// slowly that it is polled every few minutes and drawn as whole gigabytes, so the icon
/// repaints once in hours rather than once a tick.
/// </summary>
public static class SpaceSensor
{
	[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
	[return: MarshalAs(UnmanagedType.Bool)]
	private static extern bool GetDiskFreeSpaceExW(string directory, out ulong freeForCaller, out ulong total, out ulong free);

	internal static List<(string Name, double FreeGb, double TotalGb)> ReadLocal() =>
		Read(DriveInfo.GetDrives().Where(d => d.DriveType is DriveType.Fixed or DriveType.Removable or DriveType.Ram)
			 .Select(d => d.Name.TrimEnd('\\')));

	public static List<(string Name, double FreeGb, double TotalGb)> Read(IEnumerable<string> volumes)
	{
		const double gb = 1024.0 * 1024 * 1024;
		var result = new List<(string, double, double)>();
		foreach (var name in volumes)
		{
			try
			{
				if (!GetDiskFreeSpaceExW(name + "\\", out var free, out var total, out _) || total == 0) continue;
				result.Add((name, free / gb, total / gb));
			}
			catch (Exception)
			{
				// A volume that went away between the counter read and this call — skip it.
			}
		}
		return result;
	}
}

/// <summary>
/// GPU load, memory and temperature straight from nvml.dll (ships with the NVIDIA driver).
/// Every card is read, not just the first one — a workstation with two of them used to show
/// only one and give no hint that the other existed.
/// </summary>
public sealed class GpuSensor : IDisposable
{
	[DllImport("nvml.dll", EntryPoint = "nvmlInit_v2")] private static extern int NvmlInit();
	[DllImport("nvml.dll", EntryPoint = "nvmlShutdown")] private static extern int NvmlShutdown();
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetCount_v2")] private static extern int NvmlGetCount(out uint count);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetHandleByIndex_v2")] private static extern int NvmlGetHandle(uint index, out IntPtr device);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetName", CharSet = CharSet.Ansi)] private static extern int NvmlGetName(IntPtr device, StringBuilder name, uint length);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetUtilizationRates")] private static extern int NvmlGetUtilization(IntPtr device, out NvmlUtilization util);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetMemoryInfo")] private static extern int NvmlGetMemory(IntPtr device, out NvmlMemory mem);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetTemperature")] private static extern int NvmlGetTemperature(IntPtr device, uint sensorType, out uint temp);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetFanSpeed_v2")] private static extern int NvmlGetFanDuty(IntPtr device, uint fan, out uint speed);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetFanSpeedRPM")] private static extern int NvmlGetFanRpm(IntPtr device, ref NvmlFanSpeedInfo info);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetNumFans")] private static extern int NvmlGetNumFans(IntPtr device, out uint count);
	[DllImport("nvml.dll", EntryPoint = "nvmlDeviceGetUUID", CharSet = CharSet.Ansi)] private static extern int NvmlGetUuid(IntPtr device, StringBuilder uuid, uint length);

	[DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
	private static extern IntPtr LoadLibraryExW(string path, IntPtr file, DllImportSearchPath flags);
	private const int NvmlNotSupported = 3;
	private const int NvmlFunctionNotFound = 13;
	private const int NvmlUninitialized = 1;
	private const int NvmlGpuIsLost = 15;
	private const int NvmlUnknown = 999;

	/// <summary>
	/// Hard ceiling on cards, only so a broken driver cannot make this loop for ever. The tray
	/// limit is *not* enforced here: sources are cut down by the GUID pool, which is the one
	/// place that knows how many slots there are and the one place that reports the overflow.
	/// </summary>
	private const int MaxCards = 32;

	/// <summary>Never re-initialise more than once a minute; a card that is really gone stays gone.</summary>
	private const int ReinitEveryMs = 60000;

	[StructLayout(LayoutKind.Sequential)]
	private struct NvmlUtilization { public uint Gpu; public uint Memory; }

	[StructLayout(LayoutKind.Sequential)]
	private struct NvmlFanSpeedInfo { public uint Version; public uint Fan; public uint Speed; }

	[StructLayout(LayoutKind.Sequential)]
	private struct NvmlMemory { public ulong Total; public ulong Free; public ulong Used; }

	private sealed class Card
	{
		public int Index;
		public IntPtr Handle;
		public string Name;
		public string Key;
		public bool FanRpmSupported = true;
		public bool FanDutySupported = true;
		public uint UnsupportedFanRpm;
		public uint Fans = 1;
	}

	private List<Card> _cards = new();
	private bool _ready;
	private int _lostStreak;
	private readonly HashSet<string> _knownCards = new(StringComparer.Ordinal);
	private long _probeCountAt = long.MaxValue;

	/// <summary>
	/// When the next attempt to bring NVML up is allowed. A separate piece of state from the error
	/// streak on purpose: <c>Reinit</c> used to zero the streak *before* trying, so a failed
	/// attempt left "not ready" with a streak of zero — and the only path back asked for a streak
	/// above zero. One failure therefore meant the GPU icons never came back, whatever happened to
	/// the driver afterwards.
	/// </summary>
	private long _retryAt;
	private readonly Func<List<GpuReading>> _poll;
	private readonly Action _restart;
	private readonly Func<long> _now;
	private readonly bool _ownsLibrary;

	internal GpuSensor(Func<List<GpuReading>> poll, Action restart, Func<long> now)
	{
		_poll = poll;
		_restart = restart;
		_now = now;
		_ready = true;
	}

	/// <summary>Why NVML did not come up; shown by --once and by the diagnostics window.</summary>
	public string LastError { get; private set; }

	public int CardCount => _cards.Count;

	static GpuSensor()
	{
		// Probe System32 first, then NVIDIA Corporation\NVSMI under Program Files for older
		// driver installs. Both paths are absolute so an elevated process can load the driver
		// library without searching its application directory.
		try
		{
			NativeLibrary.SetDllImportResolver(typeof(GpuSensor).Assembly, (name, _, _) =>
			{
				if (!string.Equals(name, "nvml.dll", StringComparison.OrdinalIgnoreCase)) return IntPtr.Zero;
				var known = new[]
				{
					Path.Combine(Environment.SystemDirectory, "nvml.dll"),
					Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
								 "NVIDIA Corporation", "NVSMI", "nvml.dll"),
				};
				foreach (var candidate in known)
				{
					if (!Path.IsPathFullyQualified(candidate) || !File.Exists(candidate)) continue;
					var handle = LoadLibraryExW(candidate, IntPtr.Zero,
						DllImportSearchPath.UseDllDirectoryForDependencies | DllImportSearchPath.System32);
					if (handle != IntPtr.Zero) return handle;
				}
				// Failing, not falling back. Returning IntPtr.Zero hands the name back to the
				// default probing order, which starts with the folder the executable is in — so on
				// every machine without an NVIDIA driver, which is the ordinary case, a DLL dropped
				// next to TrayMon.exe would have been loaded into a process holding an elevated
				// token. That is precisely what naming the absolute paths was for.
				// Named relative to their known folders: this text reaches --once, whose output is
				// promised to carry no absolute paths.
				throw new DllNotFoundException(
					@"nvml.dll не найдена по доверенным путям (System32\nvml.dll; " +
					@"%ProgramFiles%\NVIDIA Corporation\NVSMI\nvml.dll)");
			});
		}
		catch (Exception) { /* already set, or the runtime refused — default probing then */ }
	}

	public GpuSensor()
	{
		_ownsLibrary = true;
		_poll = ReadCards;
		_restart = Reinit;
		_now = () => Environment.TickCount64;
		// Everything: a driver too old for nvmlInit_v2 throws EntryPointNotFound, a 32-bit
		// nvml.dll on PATH throws BadImageFormat, and this runs in a field initialiser of
		// TrayApp — an escaping exception there stops the program from starting at all.
		// A failed start is retried on the same schedule as a lost driver: installing the driver
		// while the program runs used to require restarting the program, because the initial
		// failure had no path back at all.
		_retryAt = Environment.TickCount64 + ReinitEveryMs;
		var initialized = false;
		try
		{
			var rc = NvmlInit();
			if (rc != 0) { LastError = "nvmlInit вернул код " + rc; Release(); return; }
			initialized = true;
			if (!Enumerate()) { LastError = "NVML не отдал ни одной карты"; Release(); return; }
			_ready = true;
		}
		catch (Exception ex)
		{
			if (initialized) Release();
			LastError = ex.GetType().Name + ": " + ex.Message;   // no NVIDIA driver — GPU rows stay empty
		}
	}

	/// <summary>
	/// Lets a partially initialised library go. nvmlInit that returns an error may still have
	/// taken resources, and so has one that came up and then failed to enumerate.
	/// </summary>
	private static void Release()
	{
		try { NvmlShutdown(); } catch (Exception) { /* nothing was up */ }
	}

	private bool Enumerate(bool probe = false)
	{
		if (NvmlGetCount(out var count) != 0) count = 1;
		count = Math.Min(count, MaxCards);
		if (probe && count <= _cards.Count) return false;
		var cards = new List<Card>();
		for (var i = 0u; i < count; i++)
		{
			if (NvmlGetHandle(i, out var device) != 0) continue;
			var card = new Card
			{
				Index = (int)i,
				Handle = device,
				Name = NameOf(device, (int)i),
				Key = KeyOf(device, (int)i),
			};
			// Asked once: a card with three fans reports the stopped one only if all of them are
			// looked at, and the count does not change while the driver is loaded.
			try
			{
				if (NvmlGetNumFans(device, out var fans) == 0 && fans is > 0 and <= 8) card.Fans = fans;
			}
			catch (EntryPointNotFoundException) { /* Older drivers expose a single fan. */ }
			cards.Add(card);
		}
		// During a probe keep working handles if some indices still cannot be opened.
		if (probe && cards.Count <= _cards.Count) return false;
		_cards = cards;
		return _cards.Count > 0;
	}

	/// <summary>
	/// Takes the library down and brings it back up. A driver reset — a TDR, or simply a driver
	/// update on a machine that has been logged in for a month — invalidates every handle for
	/// good, and there was no path back: the GPU icons stayed grey until the process was
	/// restarted. nvidia-smi survives the same event this way.
	/// </summary>
	private void Reinit()
	{
		// The next attempt is scheduled before this one runs, and the error streak is left alone:
		// what decides whether a retry is allowed is time, not how many errors happened to be
		// counted. The previous order — zero the streak, then try — made a failed attempt the last
		// one for the lifetime of the process.
		_retryAt = Environment.TickCount64 + ReinitEveryMs;
		try
		{
			Release();
			_ready = false;
			var rc = NvmlInit();
			if (rc != 0) { LastError = "nvmlInit после сброса драйвера вернул код " + rc; Release(); return; }
			if (!Enumerate()) { LastError = "после сброса драйвера NVML не отдал ни одной карты"; Release(); return; }
			_ready = true;
			_lostStreak = 0;
			LastError = null;
		}
		catch (Exception ex)
		{
			LastError = ex.GetType().Name + ": " + ex.Message;
			Release();
		}
	}

	/// <summary>
	/// The tail of the card's NVML UUID — stable across reboots, driver updates and a reshuffled
	/// PCI order, which the enumeration index is not. Shortened to eight characters because it
	/// ends up in the settings file as part of an icon id that a person has to read.
	/// </summary>
	private static string KeyOf(IntPtr device, int index)
	{
		try
		{
			var buffer = new StringBuilder(96);
			if (NvmlGetUuid(device, buffer, (uint)buffer.Capacity) == 0 && buffer.Length >= 8)
			{
				var uuid = buffer.ToString().Trim();
				return uuid.Substring(uuid.Length - 8);
			}
		}
		catch (Exception) { /* older driver without the entry point */ }
		return index.ToString(System.Globalization.CultureInfo.InvariantCulture);
	}

	private static string NameOf(IntPtr device, int index)
	{
		try
		{
			var buffer = new StringBuilder(96);
			if (NvmlGetName(device, buffer, (uint)buffer.Capacity) == 0 && buffer.Length > 0)
				return buffer.ToString();
		}
		catch (Exception) { /* older driver without the entry point */ }
		return "GPU " + (index + 1);
	}

	public void Read(Readings r)
	{
		if (!_ready)
		{
			// Not ready and past the cool-down: the driver may have come back since. No condition
			// on the error streak — see _retryAt.
			if (_now() >= _retryAt) Restart();
			if (!_ready) { r.Gpus = new List<GpuReading>(); return; }
		}
		try
		{
			var cards = _poll();
			var lost = cards.Count(g => g.LoadCode != 0 && g.MemCode != 0 && g.TempCode != 0);
			r.Gpus = cards;

			// Even one lost handle needs enumeration again. A healthy neighbour does not
			// repair it. The shared cooldown still limits restarts to once a minute.
			var identified = 0;
			foreach (var card in cards)
			{
				if (card.Key is not { Length: 8 } key) continue;
				_knownCards.Add(key);
				identified++;
			}
			if (lost > 0 || cards.Count == 0) _lostStreak++;
			else { _lostStreak = 0; LastError = null; }
			var missing = identified < _knownCards.Count;
			if ((_lostStreak >= 3 || missing) && _now() >= _retryAt)
			{
				Restart();
				if (missing && _ready)
				{
					// Give a partial enumeration one retry, then learn the new set from the
					// next poll. A removed card must not restart its healthy neighbour forever.
					_knownCards.Clear();
					_probeCountAt = _retryAt;
				}
			}
		}
		catch (Exception ex)
		{
			// A driver reset pulls the handles out from under us. Publishing an empty list rather
			// than leaving the old one: "no value" is what makes a slot go grey, and a coloured
			// plate over numbers from before the reset is the failure this program is written
			// to avoid. The reason goes into the tooltip through LastError.
			LastError = ex.GetType().Name + ": " + ex.Message;
			r.Gpus = new List<GpuReading>();
			_lostStreak++;
			// The same path as a run of error codes. An exception used to bypass the Reinit call,
			// which sat inside the try block it had just left, so a driver that throws instead of
			// returning a code was never recovered from.
			if (_lostStreak >= 3 && _now() >= _retryAt) Restart();
		}
	}

	private void Restart()
	{
		_retryAt = _now() + ReinitEveryMs;
		_restart();
	}

	private List<GpuReading> ReadCards()
	{
		// Unlike the Rust reader we cache handles. Keep looking for a returning card
		// after a confirmed removal without tearing down NVML on each probe.
		if (_now() >= _probeCountAt)
		{
			_probeCountAt = _now() + ReinitEveryMs;
			Enumerate(probe: true);
		}
		var readings = new List<GpuReading>(_cards.Count);
		foreach (var card in _cards) readings.Add(ReadCard(card));
		return readings;
	}

	private GpuReading ReadCard(Card card)
	{
		double? load = null, temp = null, memLoad = null, fanRpm = null, fanDuty = null;
		double usedGb = 0, totalGb = 0;

		var utilRc = NvmlGetUtilization(card.Handle, out var util);
		if (utilRc == 0) load = util.Gpu;
		else if (utilRc is NvmlGpuIsLost or NvmlUninitialized or NvmlUnknown)
			// "No NVIDIA driver" is what the icon used to say here, and it was wrong in the one
			// case that matters: the driver is there, the card is not.
			LastError = "NVML: карта не отвечает (код " + utilRc + ")";

		var memRc = NvmlGetMemory(card.Handle, out var mem);
		if (memRc == 0 && mem.Total > 0)
		{
			const double gb = 1024.0 * 1024 * 1024;
			usedGb = mem.Used / gb;
			totalGb = mem.Total / gb;
			memLoad = 100.0 * mem.Used / mem.Total;
		}
		var tempRc = NvmlGetTemperature(card.Handle, 0 /* NVML_TEMPERATURE_GPU */, out var t);
		if (tempRc == 0) temp = t;

		// Prefer real RPM; older drivers only expose the duty cycle. A successful call reporting
		// zero means the fan has stopped — which is the whole point of the fan icon — so it must
		// not be mistaken for "this driver cannot answer": every card with a zero-RPM idle mode
		// stops its fans at the desktop, and treating that as "unsupported" left the icon showing
		// the last speed from when the card was busy.
		//
		// Every fan of the card, not fan 0: on a three-fan card one stopped fan is the failure
		// worth an icon, and reading only the first one hid it completely. The slowest wins, for
		// the same reason.
		var drivenFanStopped = false;
		var channels = new (double? Rpm, double? Duty)[card.Fans];
		for (var fan = 0u; fan < card.Fans; fan++)
		{
			double? rpm = null, requested = null;
			if (card.FanRpmSupported && (card.UnsupportedFanRpm & (1u << (int)fan)) == 0)
			{
				try
				{
					var info = new NvmlFanSpeedInfo
					{
						Version = (uint)(Marshal.SizeOf<NvmlFanSpeedInfo>() | (1 << 24)),
						Fan = fan,
					};
					var rc = NvmlGetFanRpm(card.Handle, ref info);
					if (rc == 0) rpm = info.Speed;
					else if (rc == NvmlFunctionNotFound) card.FanRpmSupported = false;
					else if (rc == NvmlNotSupported) card.UnsupportedFanRpm |= 1u << (int)fan;
				}
				catch (EntryPointNotFoundException) { card.FanRpmSupported = false; }
			}
			if (card.FanDutySupported)
			{
				try
				{
					var rc = NvmlGetFanDuty(card.Handle, fan, out var duty);
					if (rc == 0) requested = duty;
					else if (rc == NvmlFunctionNotFound) card.FanDutySupported = false;
				}
				catch (EntryPointNotFoundException) { card.FanDutySupported = false; }
			}
			if (rpm.HasValue) fanRpm = fanRpm.HasValue ? Math.Min(fanRpm.Value, rpm.Value) : rpm;
			if (requested.HasValue) fanDuty = fanDuty.HasValue ? Math.Max(fanDuty.Value, requested.Value) : requested;
			channels[fan] = (rpm, requested);
			drivenFanStopped |= DrivenStop(rpm, requested);
		}

		return new GpuReading(card.Index, card.Name, load, temp, fanRpm, fanDuty, memLoad, usedGb, totalGb)
		{
			Key = card.Key,
			LoadCode = load.HasValue ? 0 : utilRc,
			MemCode = memLoad.HasValue ? 0 : memRc == 0 ? NvmlUnknown : memRc,
			TempCode = tempRc,
			DrivenFanStopped = drivenFanStopped,
			FanChannels = channels,
		};
	}

	internal static bool DrivenStop(double? rpm, double? duty) => rpm == 0 && duty > 0;

	public void Dispose()
	{
		if (_ready && _ownsLibrary) Release();
		_ready = false;
	}
}

/// <summary>
/// CPU package temperature, NVMe temperatures and motherboard fan speeds via
/// LibreHardwareMonitor. Costs differ a lot — CPU ~40 ms, motherboard ~7 ms, storage a SMART
/// query — so the caller refreshes them on different schedules. The GPU is deliberately not
/// enabled here: LibreHardwareMonitor spends ~68 ms per GPU update, while NVML answers in ~3 ms.
/// HDDs behind the Intel RAID volume are invisible here — nothing in the stack exposes them.
///
/// The CPU and the board are read under one lock: one <c>Computer</c> is one handle to a ring-0
/// driver with shared buffers, and the CPU path switches thread affinity — none of it is
/// documented as safe to enter from two threads, and the schedules do land on the same tick.
/// The drives are read under a lock of their own. Their path touches neither the ring-0 driver
/// nor the affinity — every drive is a storage handle of its own and a DeviceIoControl with no
/// time limit — and sharing the lock meant one SMART query hanging on a dying disk or a USB
/// bridge greyed out the CPU temperature and every fan for as long as it hung.
/// </summary>
public sealed class LhmSensor : IDisposable
{
	/// <summary>How long closing the library waits for a read still in flight. Past it the
	/// library is left open: unloading it under a query is how the process went down on exit.</summary>
	private const int CloseWaitMs = 3000;

	private readonly Computer _computer;
	private readonly object _gate = new();
	private readonly object _storageGate = new();
	private readonly List<DiskReading> _disks = new();
	private volatile bool _closed;

	/// <summary>Set when <see cref="Dispose"/> gave up waiting for a read and did not close the
	/// library — its ring-0 driver then stays loaded until the machine restarts.</summary>
	public bool LeftOpen { get; private set; }

	public bool Available { get; }

	/// <summary>Switched off in the settings rather than unavailable — a deliberate choice, and
	/// the interface has to say so instead of reporting a blocked driver.</summary>
	public bool Disabled { get; private set; }

	/// <summary>
	/// The library opened but its kernel driver cannot read anything. WinRing0 1.2.0 — the driver
	/// this version ships — is on the Microsoft vulnerable-driver block list and is refused by
	/// HVCI (Memory Integrity, on by default on new Windows 11) and quarantined by Defender.
	/// <c>Computer.Open()</c> does not throw when that happens, so "loaded" used to be printed
	/// next to permanently empty temperatures — the one unfixable state looking exactly like the
	/// working one.
	/// </summary>
	public bool DriverBlocked { get; private set; }

	/// <summary>Whether the ring-0 device could be locked down; see <see cref="RestrictRing0"/>.</summary>
	public string Ring0Note { get; private set; }

	/// <summary>Why the sensor library did not come up; shown by --once.</summary>
	public string LastError { get; private set; }

	/// <param name="settings">
	/// <c>UseSensorDriver = false</c> keeps the library — and the ring-0 driver it loads —
	/// unopened. Somebody who only wants CPU load, memory, network and disk temperatures has no
	/// reason to carry a block-listed driver for readings they are not looking at, and switching
	/// the source off is a different thing from it failing: the icons say "выключено в настройках"
	/// rather than blaming HVCI.
	/// </param>
	public LhmSensor(SensorSettings settings = null)
	{
		if (settings is not null && !settings.UseSensorDriver)
		{
			Available = false;
			Disabled = true;
			LastError = "выключено настройкой Sensors.UseSensorDriver — драйвер датчиков не загружался";
			return;
		}
		try
		{
			_computer = new Computer
			{
				// Stays off on purpose and is written out rather than left to the default: one
				// GPU update here costs ~68 ms against ~4 ms through NVML, so switching this on
				// would multiply the price of the whole program by seventeen for that source.
				IsGpuEnabled = false,
			};
			_computer.Open();
			// Enumerate slow Super I/O and storage devices only after restricting the driver.
			RestrictRing0();
			_computer.IsCpuEnabled = true;
			_computer.IsMotherboardEnabled = true;
			_computer.IsStorageEnabled = true;
			Available = true;
			Probe();
		}
		catch (Exception ex)
		{
			// The library itself refused to open. Not "not elevated": without an elevated token it
			// opens perfectly well and then reads nothing — Probe() and SensorHint() say that one.
			try { _computer?.Close(); } catch (Exception) { /* Preserve the initialization error. */ }
			Available = false;
			LastError = ex.GetType().Name + ": " + ex.Message;
		}
	}

	/// <summary>
	/// Asks the CPU for a temperature once, at startup, so a driver that loaded but cannot read
	/// is reported as broken instead of as working. Only meaningful with an elevated token —
	/// without one the library returns null for every temperature by design, and the menu
	/// already says so.
	/// </summary>
	private void Probe()
	{
		if (!TrayApp.IsElevated) return;
		try
		{
			foreach (var hw in _computer.Hardware.Where(h => h.HardwareType == HardwareType.Cpu))
			{
				hw.Update();
				if (hw.Sensors.Any(s => s.SensorType == SensorType.Temperature && s.Value.HasValue)) return;
			}
			DriverBlocked = true;
			LastError = "драйвер датчиков загружен, но не читает MSR — вероятно, заблокирован " +
						"(целостность памяти HVCI или антивирус: WinRing0 в блок-листе Microsoft)";
		}
		catch (Exception ex)
		{
			LastError = ex.GetType().Name + ": " + ex.Message;
		}
	}

	// ---- ring-0 device hardening ----

	private const uint ReadControl = 0x00020000, WriteDac = 0x00040000;
	private const uint OpenExisting = 3;
	private const int SeKernelObject = 6;
	private const uint DaclSecurityInformation = 0x00000004;
	private const uint ProtectedDaclSecurityInformation = 0x80000000;

	[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
	private static extern IntPtr CreateFileW(string name, uint access, uint share, IntPtr security,
											 uint disposition, uint flags, IntPtr template);

	[DllImport("kernel32.dll", SetLastError = true)]
	[return: MarshalAs(UnmanagedType.Bool)]
	private static extern bool CloseHandle(IntPtr handle);

	[DllImport("advapi32.dll")]
	private static extern uint SetSecurityInfo(IntPtr handle, int objectType, uint securityInfo,
											   IntPtr owner, IntPtr group, byte[] dacl, IntPtr sacl);

	/// <summary>
	/// Narrows the DACL of the WinRing0 device to Administrators and SYSTEM.
	///
	/// WinRing0 1.2.0 creates <c>\\.\WinRing0_1_2_0</c> with no restricting DACL (CVE-2020-14979),
	/// and the driver stays loaded for as long as TrayMon runs. Any unprivileged process on the
	/// machine can then open it and read and write MSRs, I/O ports and physical memory — local
	/// privilege escalation handed over by a monitor. The library's own handle is already open,
	/// so tightening the device afterwards costs it nothing; a failure here is not fatal, but it
	/// is recorded, because a mitigation that quietly did not happen must not look like one that did.
	/// </summary>
	private void RestrictRing0()
	{
		// Without an elevated token the library never loaded the driver in the first place, and
		// the device does not exist to be tightened. Saying "could not" there would be noise.
		if (!TrayApp.IsElevated) return;

		var handle = IntPtr.Zero;
		try
		{
			handle = CreateFileW(@"\\.\WinRing0_1_2_0", ReadControl | WriteDac, 0, IntPtr.Zero,
								 OpenExisting, 0, IntPtr.Zero);
			if (handle == IntPtr.Zero || handle == new IntPtr(-1))
			{
				Ring0Note = "устройство WinRing0 не открылось — сузить права не удалось";
				return;
			}
			// Protected, so nothing inherits back in: full access to Administrators and SYSTEM only.
			var descriptor = new System.Security.AccessControl.RawSecurityDescriptor("D:P(A;;GA;;;BA)(A;;GA;;;SY)");
			var dacl = new byte[descriptor.DiscretionaryAcl.BinaryLength];
			descriptor.DiscretionaryAcl.GetBinaryForm(dacl, 0);
			var rc = SetSecurityInfo(handle, SeKernelObject,
									 DaclSecurityInformation | ProtectedDaclSecurityInformation,
									 IntPtr.Zero, IntPtr.Zero, dacl, IntPtr.Zero);
			Ring0Note = rc == 0
				? "доступ к устройству WinRing0 ограничен администраторами"
				: "сузить права на устройство WinRing0 не удалось (код " + rc + ")";
		}
		catch (Exception ex)
		{
			Ring0Note = "сузить права на устройство WinRing0 не удалось: " + ex.Message;
		}
		finally
		{
			if (handle != IntPtr.Zero && handle != new IntPtr(-1)) CloseHandle(handle);
		}
	}

	/// <summary>CPU temperature and fan speeds in one pass, published as a single object.</summary>
	public SlowReading ReadSlow()
	{
		var reading = new SlowReading();
		if (!Available) return reading;
		lock (_gate)
		{
			if (_closed) return reading;
			try
			{
				reading.CpuTemp = ReadCpuTempLocked(out reading.CpuPackage);
				reading.Fans = ReadFansLocked();
			}
			catch (Exception ex)
			{
				LastError = ex.GetType().Name + ": " + ex.Message;
			}
		}
		return reading;
	}

	public double? ReadCpuTemp()
	{
		if (!Available) return null;
		lock (_gate)
		{
			if (_closed) return null;
			try { return ReadCpuTempLocked(out _); }
			catch (Exception ex) { LastError = ex.GetType().Name + ": " + ex.Message; return null; }
		}
	}

	public List<FanReading> ReadFans()
	{
		if (!Available) return new List<FanReading>();
		lock (_gate)
		{
			if (_closed) return new List<FanReading>();
			try { return ReadFansLocked(); }
			catch (Exception ex) { LastError = ex.GetType().Name + ": " + ex.Message; return new List<FanReading>(); }
		}
	}

	/// <summary>
	/// The package temperature, whatever the vendor calls it. "CPU Package" and "Core Max" are
	/// Intel names; a Ryzen reports "Core (Tctl/Tdie)" and "CCD1 (Tdie)", so looking only for the
	/// Intel two left every AMD machine with a permanently dead icon saying "the sensor is not
	/// answering" — and AMD is half the machines a public mirror is read on. The last resort is
	/// simply the hottest temperature the CPU reports, which is what the icon means anyway.
	/// </summary>
	private double? ReadCpuTempLocked(out string socket)
	{
		double? hottest = null;
		socket = null;
		var number = 0;
		foreach (var hw in _computer.Hardware.Where(h => h.HardwareType == HardwareType.Cpu))
		{
			number++;
			try
			{
				hw.Update();
				var temps = hw.Sensors.Where(s => s.SensorType == SensorType.Temperature && s.Value.HasValue).ToList();
				if (temps.Count == 0) continue;

				var package = temps.FirstOrDefault(s => s.Name == "CPU Package")
						   ?? temps.FirstOrDefault(s => s.Name == "Core Max")
						   ?? temps.FirstOrDefault(s => s.Name.Contains("Tctl", StringComparison.OrdinalIgnoreCase))
						   ?? temps.FirstOrDefault(s => s.Name.Contains("Tdie", StringComparison.OrdinalIgnoreCase));
				var temperature = package?.Value ?? temps.Max(s => s.Value.Value);
				if (!float.IsFinite(temperature) || hottest >= temperature) continue;
				hottest = temperature;
				socket = number.ToString(System.Globalization.CultureInfo.InvariantCulture);
			}
			catch (Exception ex) { LastError = ex.GetType().Name + ": " + ex.Message; }
		}
		if (number <= 1) socket = null;
		return hottest;
	}

	/// <summary>
	/// Fan speeds off the SuperIO chip, with the duty cycle of the matching control channel.
	/// Headers with nothing plugged in report 0 — the caller decides what to do with those.
	/// </summary>
	private List<FanReading> ReadFansLocked()
	{
		var fans = new List<FanReading>();
		foreach (var hw in _computer.Hardware.Where(h => h.HardwareType == HardwareType.Motherboard))
		{
			hw.Update();
			foreach (var sub in hw.SubHardware)
			{
				sub.Update();
				foreach (var fan in sub.Sensors.Where(s => s.SensorType == SensorType.Fan && s.Value.HasValue))
				{
					var duty = sub.Sensors
						.FirstOrDefault(s => s.SensorType == SensorType.Control && s.Name == fan.Name)?.Value;
					fans.Add(new FanReading(sub.Name, fan.Name, Math.Round(fan.Value.Value, 0),
											duty.HasValue ? Math.Round(duty.Value, 0) : null));
				}
			}
		}
		return fans;
	}

	/// <summary>
	/// Refreshes the cached disk temperatures and NVMe wear figures. Slow (SMART) — call it
	/// rarely. A disk running out of spare blocks matters more than a warm one, which is the
	/// same argument that already put the SMART verdict on the RAID icons.
	/// </summary>
	/// <param name="answered">How many drives of this model the storage driver has already given a
	/// temperature for. When that covers every such drive the library has, they are asked here only
	/// for their wear figures — an NVMe log page — and a drive without them is not asked at all.</param>
	/// <remarks>
	/// Every drive used to get a SMART read every 62 seconds, and for a SATA disk the driver had
	/// answered, all of it was thrown away: the merge takes only wear and spare from here, and SATA
	/// has neither. A SMART command is also what spins a parked hard disk up — the reason smartctl
	/// has <c>-n standby</c> — so a disk that was meant to sleep after twenty idle minutes never did.
	/// </remarks>
	public void RefreshDiskTemps(Func<string, int> answered = null)
	{
		if (!Available) return;
		var fresh = new List<DiskReading>();
		lock (_storageGate)
		{
			if (_closed) return;
			try
			{
				var storage = _computer.Hardware.Where(h => h.HardwareType == HardwareType.Storage).ToList();
				foreach (var hw in storage)
				{
					// The wear sensors exist from the moment the library opens the drive (NVMe
					// creates them in its constructor), so this is known before anything is read.
					var wears = hw.Sensors.Any(s => s.SensorType == SensorType.Level &&
													(s.Name == "Percentage Used" || s.Name == "Available Spare"));
					// By count, not by model alone: of two identical disks with one answered by the
					// driver, the other was skipped too and vanished. Which of the pair is the
					// unanswered one cannot be told without a serial, so both are read then.
					if (!wears && answered is not null &&
						answered(hw.Name) >= storage.Count(h => string.Equals(h.Name, hw.Name, StringComparison.OrdinalIgnoreCase)))
						continue;
					hw.Update();
					var t = hw.Sensors.FirstOrDefault(s => s.SensorType == SensorType.Temperature && s.Name == "Temperature");
					if (t?.Value is null) continue;
					var wear = hw.Sensors.FirstOrDefault(s => s.SensorType == SensorType.Level && s.Name == "Percentage Used")?.Value;
					var spare = hw.Sensors.FirstOrDefault(s => s.SensorType == SensorType.Level && s.Name == "Available Spare")?.Value;
					fresh.Add(new DiskReading(hw.Name, t.Value.Value, wear, spare));
				}
			}
			catch (Exception ex)
			{
				// Clearing, not keeping: a disk that stopped answering SMART used to go on showing
				// the temperature from hours ago in a normal colour, because the cache was left
				// untouched and Fade() never saw a missing value. Empty is what makes it go grey.
				LastError = ex.GetType().Name + ": " + ex.Message;
				lock (_disks) _disks.Clear();
				return;
			}
			lock (_disks) { _disks.Clear(); _disks.AddRange(fresh); }
		}
	}

	public List<DiskReading> DiskTemps()
	{
		lock (_disks) return new List<DiskReading>(_disks);
	}

	public void Dispose()
	{
		if (!Available || _closed) return;
		// Under both locks of the reads: closing the library unloads the ring-0 driver and disposes
		// the drive handles, and doing that while a query is in flight on another thread is how it
		// took the process down on exit. But not at any price: a DeviceIoControl hung on a dying
		// disk never returns, and waiting for it without a limit left a process with no icons still
		// holding the single-instance mutex — "TrayMon is already running", with nothing to see.
		var storage = Monitor.TryEnter(_storageGate, CloseWaitMs);
		var board = storage && Monitor.TryEnter(_gate, CloseWaitMs);
		try
		{
			_closed = true;
			if (!storage || !board) { LeftOpen = true; return; }
			try { _computer.Close(); } catch (Exception) { /* going away anyway */ }
		}
		finally
		{
			if (board) Monitor.Exit(_gate);
			if (storage) Monitor.Exit(_storageGate);
		}
	}
}
