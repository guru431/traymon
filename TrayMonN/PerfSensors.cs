using System.Runtime.InteropServices;

namespace TrayMon;

/// <summary>
/// Thin wrapper over PDH. One query holds many counters and a single collect refreshes every
/// object they name — which is also why a query is collected exactly as often as it is read:
/// see <see cref="PerfSensors"/>.
/// </summary>
public sealed unsafe class PdhQuery : IDisposable
{
	private const uint PDH_FMT_DOUBLE = 0x00000200;

	[DllImport("pdh.dll", CharSet = CharSet.Unicode)]
	private static extern uint PdhOpenQueryW(string dataSource, IntPtr userData, out IntPtr query);
	[DllImport("pdh.dll", CharSet = CharSet.Unicode)]
	private static extern uint PdhAddEnglishCounterW(IntPtr query, string counterPath, IntPtr userData, out IntPtr counter);
	[DllImport("pdh.dll")]
	private static extern uint PdhCollectQueryData(IntPtr query);
	[DllImport("pdh.dll")]
	private static extern uint PdhGetFormattedCounterValue(IntPtr counter, uint format, out uint type, out PdhCounterValue value);
	[DllImport("pdh.dll", CharSet = CharSet.Unicode)]
	private static extern uint PdhGetFormattedCounterArrayW(IntPtr counter, uint format, ref uint bufferSize, out uint itemCount, IntPtr items);
	[DllImport("pdh.dll")]
	private static extern uint PdhCloseQuery(IntPtr query);

	[StructLayout(LayoutKind.Explicit)]
	private struct PdhCounterValue
	{
		[FieldOffset(0)] public uint CStatus;
		[FieldOffset(8)] public double DoubleValue;
	}

	[StructLayout(LayoutKind.Sequential)]
	private struct PdhCounterItem
	{
		public IntPtr Name;
		public PdhCounterValue Value;
	}

	private IntPtr _query;

	public bool Available => _query != IntPtr.Zero;

	public PdhQuery()
	{
		if (PdhOpenQueryW(null, IntPtr.Zero, out _query) != 0) _query = IntPtr.Zero;
	}

	/// <summary>Adds a counter; returns IntPtr.Zero when the counter does not exist here.</summary>
	public IntPtr Add(string path)
	{
		if (!Available) return IntPtr.Zero;
		return PdhAddEnglishCounterW(_query, path, IntPtr.Zero, out var counter) == 0 ? counter : IntPtr.Zero;
	}

	/// <summary>Refreshes every counter of this query. Rate counters need two collects to read.</summary>
	public bool Collect() => Available && PdhCollectQueryData(_query) == 0;

	public double? Read(IntPtr counter)
	{
		if (counter == IntPtr.Zero) return null;
		if (PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, out _, out var v) != 0) return null;
		// The status is part of the answer, as it is for every element in ReadArray: PDH documents
		// the number as meaningful only under these two, and this one is the CPU icon.
		if (v.CStatus != PDH_CSTATUS_VALID_DATA && v.CStatus != PDH_CSTATUS_NEW_DATA) return null;
		return v.DoubleValue;
	}

	private const uint PDH_MORE_DATA = 0x800007D2;
	private const uint PDH_CSTATUS_VALID_DATA = 0x00000000;
	private const uint PDH_CSTATUS_NEW_DATA = 0x00000001;

	private IntPtr _buffer = IntPtr.Zero;
	private uint _bufferSize;

	/// <summary>
	/// Reads a wildcard counter as instance name → value, into a list the caller owns and reuses.
	///
	/// The buffer is kept between calls: allocating and freeing one per call, plus the extra
	/// sizing call PDH wants, made five reads per tick cost about ten times what they should.
	/// Items are read straight out of it — <c>PdhCounterItem</c> is blittable, so walking it with
	/// a pointer saves the marshaller a trip per instance, and \Process(*) has about 250 of them.
	/// </summary>
	public void ReadArray(IntPtr counter, List<(string Instance, double Value)> into, bool keepInstances = false)
	{
		into.Clear();
		if (counter == IntPtr.Zero) return;

		// Four attempts, not two. The first sizes the buffer and the second reads — but the set
		// of instances can grow in between, and for \Process(*) it regularly does, because
		// processes start all the time. Two attempts meant the whole list came back empty.
		for (var attempt = 0; attempt < 4; attempt++)
		{
			var size = _bufferSize;
			var rc = PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, ref size, out var count, _buffer);
			if (rc == 0)
			{
				if (count > into.Capacity) into.Capacity = (int)count;
				var items = (PdhCounterItem*)_buffer;
				for (var i = 0u; i < count; i++)
				{
					var name = Marshal.PtrToStringUni(items[i].Name);
					if (string.IsNullOrEmpty(name)) continue;
					// The array as a whole succeeds while individual elements do not: an instance
					// that appeared after the previous collect has no baseline for a rate counter,
					// and one that exited has none at all. Both hand back a zero or a stray number
					// that reads as a real measurement — every twelve seconds among ~250 processes,
					// every six among adapters and volumes.
					var status = items[i].Value.CStatus;
					if ((status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA) &&
						double.IsFinite(items[i].Value.DoubleValue))
						into.Add((name, items[i].Value.DoubleValue));
					else if (keepInstances) into.Add((name, double.NaN));
				}
				return;
			}
			const uint limit = 16 * 1024 * 1024;
			if (rc != PDH_MORE_DATA || size == 0 || size > limit) return;
			size = Math.Min(limit, size + 512);

			// The new block first, then the old one freed: an AllocHGlobal that throws after the
			// free left _buffer pointing at released memory, which the next read handed to PDH and
			// Dispose freed a second time.
			var grown = Marshal.AllocHGlobal((int)size);
			if (_buffer != IntPtr.Zero) Marshal.FreeHGlobal(_buffer);
			_buffer = grown;
			_bufferSize = size;
		}
	}

	public void Dispose()
	{
		if (_query != IntPtr.Zero) PdhCloseQuery(_query);
		_query = IntPtr.Zero;
		if (_buffer != IntPtr.Zero) Marshal.FreeHGlobal(_buffer);
		_buffer = IntPtr.Zero;
		_bufferSize = 0;
	}
}

/// <summary>
/// CPU load, network throughput and per-volume disk throughput — everything that comes from
/// performance counters.
///
/// Three queries, each collected only when it is read. A rate counter is the difference between
/// the last two collects, so network and volumes used to share the CPU query, be collected on
/// every tick and be read on every third: the icons, the five-minute line, the CSV trail and the
/// bandwidth thresholds all saw the last two seconds of every six, and two collects of the
/// Network Interface and LogicalDisk objects out of three were thrown away. In a query of their
/// own the rate covers the whole interval — which also means a short burst shows as its average
/// over those six seconds. Measured, median of fifteen rounds of forty: one collect of the CPU
/// counter alone 0.04 M cycles (0.2 ms), of the network and volume objects 2.6 M (1.5 ms), of all
/// six together 2.8 M (2 ms) — so six seconds cost 2.7 M cycles of collects instead of 8.4 M.
///
/// CPU deliberately uses the hypervisor counter: on a Hyper-V host the plain \Processor counter
/// only sees the root partition — it read 13 % while the machine was actually 65 % busy.
/// </summary>
public sealed class PerfSensors : IDisposable
{
	private const string HyperVCpu = @"\Hyper-V Hypervisor Logical Processor(_Total)\% Total Run Time";
	private const string PlainCpu = @"\Processor Information(_Total)\% Processor Time";

	private readonly PdhQuery _query = new();
	private readonly PdhQuery _ioQuery = new();
	private readonly PdhQuery _processQuery = new();
	private readonly IntPtr _cpu, _netIn, _netOut, _netBandwidth, _diskRead, _diskWrite, _processIo;

	private readonly string[] _notPhysical;
	private readonly string[] _include;
	private readonly NetSettings _net;

	/// <summary>
	/// Physical adapters PDH listed at the last read, link or no link. An adapter that is still
	/// enumerated but carries nothing has an unplugged cable; one that is gone has been disabled
	/// or removed. Telling those apart is the whole reason the network icon greys out at all.
	/// </summary>
	private readonly HashSet<string> _adapters = new(StringComparer.OrdinalIgnoreCase);

	/// <summary>When the process query was last collected, for the baseline rule in
	/// <see cref="TopIoProcesses"/>.</summary>
	private long _processCollectedAt;

	// Scratch lists, reused every tick. The number of adapters and volumes barely changes, so
	// there is no reason to hand the collector a fresh set of lists six times a minute.
	private readonly List<(string Instance, double Value)> _in = new();
	private readonly List<(string Instance, double Value)> _out = new();
	private readonly List<(string Instance, double Value)> _bandwidth = new();
	private readonly List<(string Instance, double Value)> _reads = new();
	private readonly List<(string Instance, double Value)> _writes = new();
	private readonly List<(string Instance, double Value)> _processIoRaw = new();
	private readonly HashSet<string> _volumeNames = new(StringComparer.Ordinal);
	private readonly Dictionary<string, double> _receivedBy = new(StringComparer.Ordinal);
	private readonly Dictionary<string, double> _readBy = new(StringComparer.Ordinal);
	private readonly Dictionary<string, double> _sentBy = new(StringComparer.Ordinal);
	private readonly Dictionary<string, double> _bandwidthBy = new(StringComparer.Ordinal);
	private readonly Dictionary<string, double> _writtenBy = new(StringComparer.Ordinal);

	// Whether a name is a physical adapter is decided by substring matching against eleven
	// patterns — deterministic per name, and the same handful of names come back every tick.
	private readonly Dictionary<string, bool> _physical = new(StringComparer.Ordinal);

	private static readonly Comparison<(string Name, double? InMb, double? OutMb, double LinkMb)> ByNetName =
		(a, b) => string.Compare(a.Name, b.Name, StringComparison.OrdinalIgnoreCase);
	private static readonly Comparison<(string Name, double? ReadMb, double? WriteMb)> ByVolumeName =
		(a, b) => string.Compare(a.Name, b.Name, StringComparison.Ordinal);

	public string CounterInUse { get; } = "none";

	public PerfSensors(NetSettings net = null)
	{
		_net = net;
		_notPhysical = net?.Filters ?? NetSettings.BuiltInNotPhysical;
		_include = net?.Included ?? Array.Empty<string>();

		_cpu = _query.Add(HyperVCpu);
		if (_cpu != IntPtr.Zero) CounterInUse = HyperVCpu;
		else
		{
			_cpu = _query.Add(PlainCpu);
			if (_cpu != IntPtr.Zero) CounterInUse = PlainCpu;
		}

		_netIn = _ioQuery.Add(@"\Network Interface(*)\Bytes Received/sec");
		_netOut = _ioQuery.Add(@"\Network Interface(*)\Bytes Sent/sec");
		_netBandwidth = _ioQuery.Add(@"\Network Interface(*)\Current Bandwidth");
		_diskRead = _ioQuery.Add(@"\LogicalDisk(*)\Disk Read Bytes/sec");
		_diskWrite = _ioQuery.Add(@"\LogicalDisk(*)\Disk Write Bytes/sec");
		_query.Collect();   // first collect only establishes the baseline
		_ioQuery.Collect();

		// Kept in its own query: ~250 instances are not worth collecting on every tick.
		_processIo = _processQuery.Add(@"\Process(*)\IO Data Bytes/sec");
		_processQuery.Collect();
		_processCollectedAt = Environment.TickCount64;
	}

	/// <summary>
	/// Hours since the machine booted.
	///
	/// This used to be <c>\System\System Up Time</c> in a PDH query of its own, kept apart
	/// because collecting the <c>System</c> object walks the process table and cost 5.7 ms per
	/// tick against 1.8 when it shared the main query. GetTickCount64 answers the same question —
	/// milliseconds since boot, sleep included, exactly like that counter — for no query, no
	/// collect and no schedule. The lesson the counter taught (look at the object, not at the
	/// counter) is still true; <c>\Process(*)</c> illustrates it and is actually needed.
	/// </summary>
	public static double ReadUptime() => Environment.TickCount64 / 3_600_000.0;

	/// <summary>
	/// Refreshes CPU always; network and volumes only when asked, and only then is their query
	/// collected. Uptime is not here: see <see cref="ReadUptime"/>.
	/// </summary>
	public void Read(Readings r, bool includeIo)
	{
var cpu = _query.Collect() ? _query.Read(_cpu) : null;
		r.CpuLoad = cpu.HasValue ? Math.Clamp(cpu.Value, 0, 100) : null;
		if (!includeIo) return;
		r.Nets.Clear();
		r.Volumes.Clear();
		r.IoCollectFailed = !_ioQuery.Collect();
		if (r.IoCollectFailed) return;
		r.IoAt = Environment.TickCount64;

		const double mb = 1024.0 * 1024;
		const double netMb = 1_000_000.0;
		_ioQuery.ReadArray(_netIn, _in, keepInstances: true);
		_ioQuery.ReadArray(_netOut, _out, keepInstances: true);
		_ioQuery.ReadArray(_netBandwidth, _bandwidth, keepInstances: true);
		Index(_in, _receivedBy);
		Index(_out, _sentBy);
		Index(_bandwidth, _bandwidthBy);
		_adapters.Clear();
		AddNames(_in, _adapters);
		AddNames(_out, _adapters);
		AddNames(_bandwidth, _adapters);
		foreach (var name in _adapters)
		{
			if (!IsPhysical(name)) continue;
			var inMb = Direction(_receivedBy, name, netMb);
			var outMb = Direction(_sentBy, name, netMb);
			var linkMb = Direction(_bandwidthBy, name, 8 * netMb);
			// A proven idle adapter with no link is filtered before applying configured speed.
			if ((linkMb ?? 0) <= 0 && inMb is <= 0 && outMb is <= 0) continue;
			var configured = _net?.BandwidthFor(name);
			r.Nets.Add((name, inMb, outMb, configured.HasValue ? configured.Value / 8 : linkMb ?? 0));
		}
		r.Nets.Sort(ByNetName);

		_ioQuery.ReadArray(_diskRead, _reads, keepInstances: true);
		_ioQuery.ReadArray(_diskWrite, _writes, keepInstances: true);
		Index(_reads, _readBy);
		Index(_writes, _writtenBy);
		_volumeNames.Clear();
		AddNames(_reads, _volumeNames);
		AddNames(_writes, _volumeNames);
		foreach (var name in _volumeNames)
			if (IsVolume(name))
				r.Volumes.Add((name, Direction(_readBy, name, mb), Direction(_writtenBy, name, mb)));
		r.Volumes.Sort(ByVolumeName);
	}

	private static void AddNames(List<(string Instance, double Value)> samples, HashSet<string> names)
	{
		foreach (var sample in samples) names.Add(sample.Instance);
	}

	internal static double? Direction(Dictionary<string, double> values, string name, double divisor) =>
		values.TryGetValue(name, out var value) && double.IsFinite(value) ? value / divisor : null;

	/// <summary>
	/// Builds the name → value lookup for one counter. Matching two wildcard arrays by walking
	/// one of them per element of the other was O(n²) with a string compare and a fresh closure
	/// at every step, over 15-40 instances.
	/// </summary>
	private static void Index(List<(string Instance, double Value)> items, Dictionary<string, double> into)
	{
		into.Clear();
		foreach (var x in items) into[x.Instance] = x.Value;
	}

	/// <summary>Adapters PDH still lists, whether or not they have a link. See <see cref="_adapters"/>.</summary>
	public bool AdapterStillThere(string name) => _adapters.Contains(name);

	/// <summary>
	/// Processes with the most I/O, summed per executable name. Counted across all devices —
	/// per-process counters do not split by volume, and the only thing that would is a kernel
	/// trace costing 5-10 % of a core.
	///
	/// A rate counter in PDH is the delta between the last two collects, and this query is only
	/// collected when the volumes are actually moving. After a quiet night the first sample would
	/// therefore report the average over that whole night and name whichever process was busy
	/// before it went quiet — so a sample that follows a long gap is used as a baseline only.
	/// </summary>
	public List<(string Name, double Mb)> TopIoProcesses(int take, int maxGapMs)
	{
		var now = Environment.TickCount64;
		var stale = now - _processCollectedAt > maxGapMs;
		_processQuery.Collect();
		_processCollectedAt = now;
		if (stale) return new List<(string, double)>();

		const double mb = 1024.0 * 1024;
		_processQuery.ReadArray(_processIo, _processIoRaw);
		// Summed by name: four Code processes doing 24, 18, 6 and 2 MB/s are one editor, and
		// three rows of the same name pushed everything else out of a list of three.
		var byName = new Dictionary<string, double>(StringComparer.OrdinalIgnoreCase);
		foreach (var x in _processIoRaw)
		{
			if (x.Value <= 0 || x.Instance == "_Total" || x.Instance == "Idle") continue;
			// PDH invents "chrome#3" for duplicates; the name before the '#' is the process.
			var hash = x.Instance.IndexOf('#');
			var name = hash > 0 ? x.Instance.Substring(0, hash) : x.Instance;
			byName.TryGetValue(name, out var sum);
			byName[name] = sum + x.Value;
		}
		return byName
			.OrderByDescending(p => p.Value)
			.Take(take)
			.Select(p => (p.Key, p.Value / mb))
			.ToList();
	}

	private bool IsPhysical(string instance)
	{
		if (_physical.TryGetValue(instance, out var known)) return known;
		// The set of adapter descriptions on a machine is small and stable, but PDH invents
		// "_2", "_3" suffixes for duplicates and a process running for months should not be
		// able to grow this without bound.
		if (_physical.Count >= 256) _physical.Clear();
		return _physical[instance] = MatchesAdapter(instance, _include, _notPhysical);
	}

	internal static bool MatchesAdapter(string instance, string[] include, string[] exclude)
	{
		// An explicit include wins over the denylist. Switching the VPN or the virtual adapter you
		// actually watch back on used to mean copying the whole built-in denylist out of the README
		// and editing it — and every substring forgotten on the way brought back a Bluetooth icon.
		foreach (var wanted in include)
			if (instance.Contains(wanted, StringComparison.OrdinalIgnoreCase)) return true;
		foreach (var bad in exclude)
			if (instance.Contains(bad, StringComparison.OrdinalIgnoreCase)) return false;
		return true;
	}

	/// <summary>Keeps lettered volumes: "_Total" and "HarddiskVolume5" are not interesting here.</summary>
	private static bool IsVolume(string instance) =>
		instance.Length >= 2 && char.IsLetter(instance[0]) && instance[1] == ':';

	public void Dispose()
	{
		_query.Dispose();
		_ioQuery.Dispose();
		_processQuery.Dispose();
	}
}
