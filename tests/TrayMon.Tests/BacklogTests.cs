using System.Reflection;
using TrayMon;
using Xunit;
using static TrayMon.Tests.TrayState;

namespace TrayMon.Tests;

public sealed class BacklogTests
{
	private readonly TrayState _state = new();
	private Readings R => _state.Readings;
	private Config Config => _state.Config;
	private object Slot(string id) => _state.Find(id);
	private int Level(string id) => (int)Get(Slot(id), "Level");
	private string Detail(string id) => (string)Get(Slot(id), "LastDetail");
	private string Csv => _state.App.CsvRows(DateTimeOffset.UnixEpoch);
	private long _tick;

	public BacklogTests()
	{
		foreach (var id in new[] { "worst", "cpu", "ram", "free.C:", "net.LAN", "ups", "disk.X@A", "disk.X@B", "fan.gpu.12345678" })
			Config.For(id).Enabled = false;
		Set(_state.App, "_dry", false);
		foreach (var pool in new[] { "free", "net", "disk", "gpu", "vram", "gpuTemp", "gpuFan" })
			Set(_state.App, "_" + pool + "Pool", new GuidPool(pool, pool, new[] { Guid.NewGuid(), Guid.NewGuid() }));
		var ups = new UpsSensor(new UpsSettings());
		Set(ups, "<Present>k__BackingField", true);
		Set(_state.App, "_ups", ups);
	}

	private void Tick(string family, int ms = 2000)
	{
		Set(_state.App, "_tick", ++_tick);
		_state.Now += ms;
		_state.Call("NoticeSleep");
		Set(_state.App, "_upsVersion", (int)_tick);
		Set(_state.App, "_disksVersion", (int)_tick);
		if (ms < 120000) R.SpaceAt = R.UpsAt = R.DisksAt = R.IoAt = R.GpusAt = _state.Now;
		_state.Call(family);
		_state.Call("ShowWorst");
		_state.Call("Fade");
	}

	private void Free(double? gb, double total = 100)
	{
		R.Space = gb.HasValue ? new() { ("C:", gb.Value, total) } : new();
		Tick("ShowFreeSpace");
	}

	private void Ups(int status, double? minutes, double? charge = 93)
	{
		R.Ups = new() { Answered = true, Status = status, Charge = charge, RunTimeMin = minutes, NeedsNewBattery = false };
		Tick("ShowUps");
	}

	[Fact]
	public void RecoveryStartsASeparateGigabyteAlarm()
	{
		Config.For("free.C:").WarnGb = 20;
		Config.For("free.C:").CritGb = 10;
		foreach (var row in ParityTests.Cases.GetProperty("free").EnumerateArray())
		{
			Free(row[0].ValueKind == System.Text.Json.JsonValueKind.Null ? null : row[0].GetDouble(), 40);
			Assert.Equal(row[1].GetInt32(), Level("free.C:"));
		}
	}

	[Fact]
	public void RequiredAdapterCanReturnWithUnknownBandwidth()
	{
		var example = ParityTests.Cases.GetProperty("outage");
		Config.For("net.LAN").Required = true;
		R.Nets = new() { ("LAN", 2, 0, 0) };
		Tick("ShowNetwork");
		Assert.Equal(example.GetProperty("levels")[0].GetInt32(), Level("net.LAN"));
		R.Nets.Clear();
		R.IoCollectFailed = true;
		Tick("ShowNetwork");
		Set(_state.App, "_resume", true);
		Tick("ShowNetwork", example.GetProperty("gap").GetInt32());
		Assert.Equal(example.GetProperty("levels")[1].GetInt32(), Level("net.LAN"));
		Assert.Equal(_state.Now, Get(_state.App, "_resumedAt"));
		R.IoCollectFailed = false;
		R.Nets.Add(("LAN", 2, 0, 0));
		Tick("ShowNetwork");
		Assert.Equal(example.GetProperty("levels")[2].GetInt32(), Level("net.LAN"));
		Assert.Equal(example.GetProperty("events").GetInt32(), _state.Events.Count);
	}

	[Fact]
	public void SourceDetailsRemainReadableBeyondTheTrayLimit()
	{
		Config.For("net.LAN").Label = new string('x', 160);
		R.Nets = new() { ("LAN", 60, 4, 1250) };
		Tick("ShowNetwork");
		var net = Slot("net.LAN");
		Set(net, "StatsText", "5 мин " + new string('y', 60));
		var tooltip = (string)_state.Call("Tooltip", net);
		Assert.Contains("от 10000 Мбит/с", tooltip[..Math.Min(127, tooltip.Length)]);
		Set(_state.App, "_volumePool", new GuidPool("vol", "vol", new[] { Guid.NewGuid() }));
		Config.For("vol.C:").Enabled = false;
		R.Volumes = new() { ("C:", 2, 4) };
		R.TopIo = new() { ("Indexer", 105), ("Scanner", 70), ("Last process", 42) };
		R.TopIoAt = _state.Now;
		_state.Call("ShowVolumes");
		var summary = (string)_state.Call("SummaryText", false);
		Assert.Contains("Last process 42", summary);
		Assert.Contains("от 10000 Мбит/с", summary);
	}

	[Fact]
	public void OnMainsTheAlarmPreferenceRemainsCheckedAndExplained()
	{
		Config.For("battery").Enabled = false;
		R.Battery = new BatteryReading { Charge = 10, OnBattery = false };
		Tick("ShowBattery");
		var battery = Slot("battery");
		using var menu = (System.Windows.Forms.ToolStripMenuItem)_state.Call("MetricMenu", battery);
		var alarm = menu.DropDownItems.OfType<System.Windows.Forms.ToolStripMenuItem>()
			.Single(i => i.Text == "Пороговые тревоги");
		Assert.True(alarm.Checked);
		Assert.Contains("от сети", alarm.ToolTipText);
		Assert.Equal(Alarm.Normal, Level("battery"));
		R.Battery.OnBattery = true;
		Tick("ShowBattery");
		Assert.Equal(Alarm.Critical, Level("battery"));
	}

	[Fact]
	public void UptimeKeepsHoursInCsvAsTheIconSwitchesToDays()
	{
		Config.For("uptime").Enabled = false;
		foreach (var (hours, expected) in new[] { (98.4, "98"), (99, "4д"), (23976, "999д"), (24000, "999+") })
		{
			R.UptimeHours = hours;
			Tick("ShowUptime");
			Assert.Equal(expected, Get(Slot("uptime"), "LastText"));
			Assert.Contains(FormattableString.Invariant($";uptime;{hours};ч;"), Csv);
		}
	}

	[Fact]
	public void SummaryKeepsItsNameAndCountsMissingSourcesAheadOfTheLegend()
	{
		Config.For("worst").Label = "Сервер";
		Config.For("free.C:").Required = true;
		R.CpuLoad = 35;
		Tick("ShowCore");
		Free(45);
		Tick("ShowCore");
		var tooltip = (string)_state.Call("Tooltip", Slot("worst"));
		Assert.StartsWith("Сервер", tooltip);
		Assert.Contains("нет данных: 1", tooltip);
		Assert.Equal("?", Get(Slot("worst"), "LastText"));
		Assert.Contains("Худшее состояние 1: 39 усл. ед.", _state.App.PublicDiagnostics());
		var summary = (string)_state.Call("SummaryText", true);
		Assert.Contains("Свободно C:", summary.Split("По остроте")[0]);
	}

	[Fact]
	public void SummaryAndCsvDistinguishTheSameLoadBeforeAndAfterAPeak()
	{
		Config.For("worst").NotifyOnCritical = true;
		void Cpu(double load) { R.CpuLoad = load; Tick("ShowCore"); }
		Cpu(35);
		Assert.Contains("Худшее состояние 1: 39 усл. ед.", _state.App.PublicDiagnostics());
		Cpu(83);
		Assert.EndsWith(";1", Csv.Split('\n').Single(s => s.Contains(";cpu;")));
		Cpu(85);
		Cpu(83);
		Assert.EndsWith(";2", Csv.Split('\n').Single(s => s.Contains(";cpu;")));
		Assert.Contains("82,45", (string)_state.Call("SummaryText", true));
		Assert.Contains("CPU", Assert.Single(_state.Events).Text);
		Config.For("cpu").NotifyOnCritical = true;
		Cpu(70);
		Cpu(95);
		Assert.Equal(2, _state.Events.Count);
	}

	[Fact]
	public void ChangingPercentagesCannotDismissIndependentConditions()
	{
		Config.For("free.C:").CritGb = 10;
		Free(9, 50);
		R.Ups = new() { Answered = true, Status = 2, Charge = 100, RunTimeMin = 4 };
		_state.Call("ShowUps");
		Config.For("free.C:").Warn = 96;
		Config.For("free.C:").Crit = 99;
		Config.For("ups").Warn = 80;
		Config.For("ups").Crit = 90;
		_state.Call("ApplySettings");
		Assert.Equal(Alarm.Critical, Level("free.C:"));
		Assert.Equal(Alarm.Critical, Level("ups"));
		Assert.Equal(2, _state.Events.Count);
	}

	[Fact]
	public void DutyOnlyFanFadesWhenTheDriverStopsReportingDuty()
	{
		const string key = "12345678";
		foreach (var prefix in new[] { "gpu.", "gpu.temp.", "vram.", "fan.gpu." })
			Config.For(prefix + key).Enabled = false;
		Config.For("fan.gpu." + key).Required = true;
		var card = new GpuReading(0, "Test", 30, 40, null, 50, 50, 4, 8) { Key = key };
		R.Gpus = new() { card };
		Tick("ShowGpus");
		R.Gpus[0] = card with { FanDuty = null };
		Tick("ShowGpus");
		Assert.Equal(Alarm.Dead, Level("fan.gpu." + key));
		Assert.Null(Get(Slot("fan.gpu." + key), "LastValue"));
		Assert.Contains("данные пропали", Assert.Single(_state.Events).Text);
	}

	[Fact]
	public void LostTachometerIsNotEquivalentToDutyOnlyFromStartup()
	{
		foreach (var id in new[] { "gpu.", "gpu.temp.", "vram.", "fan.gpu." })
			Config.For(id + "12345678").Enabled = false;
		const string fan = "fan.gpu.12345678";
		Config.For(fan).Required = true;
		void GPU(double? rpm)
		{
			R.Gpus = new() { new GpuReading(0, "Test", 30, 40, rpm, 90, 50, 4, 8) { Key = "12345678" } };
			Tick("ShowGpus");
		}
		GPU(null);
		Assert.Equal("%", Get(Slot(fan), "LastUnit"));
		GPU(0);
		Assert.Equal(Alarm.Critical, Level(fan));
		GPU(null);
		Assert.Equal(Alarm.Dead, Level(fan));
		Assert.Contains("контроль остановки", Detail(fan));
		Assert.Equal("?", Get(Slot("worst"), "LastText"));
		GPU(900);
		Assert.Equal(3, _state.Events.Count);
		Assert.Contains("снова", _state.Events.Last().Text);
	}

	[Fact]
	public void UnknownUnitsAndZeroThresholdHaveConsistentPublicValues()
	{
		_state.Slot("free.Z:", "FreeMetric");
		_state.Slot("net.Demo", "NetMetric");
		var report = _state.App.PublicDiagnostics();
		Assert.Contains("Свободно 1: — ГБ", report);
		Assert.Contains("Сеть 1: — Мбит/с", report);
		Assert.Equal(78, Scale.Score(0, 0, 75));
		Assert.Equal(89, Scale.Score(37.5, 0, 75));
		Assert.True(Scale.Score(0.001, 0, 75) > 78);
		Assert.True(TrayApp.ParseThreshold("10,5", 100, out var value));
		Assert.Equal(10.5, value);
		Assert.True(TrayApp.ParseThreshold("10.5", 100, out _));
		Assert.False(TrayApp.ParseThreshold("1,2.3", 100, out _));
	}

	[Fact]
	public void FirstAnswerIsNotRecoveryAndDayOldLossSurvivesGuidReuse()
	{
		Config.For("free.C:").Required = true;
		Set(_state.App, "_freePool", new GuidPool("free", "free", new[] { Guid.NewGuid() }));
		var definition = typeof(TrayApp).GetField("FreeMetric", BindingFlags.Static | BindingFlags.NonPublic);
		_state.Call("Pooled", "free.C:", definition.GetValue(null), Get(_state.App, "_freePool"), "C:", "Свободно C:", true);
		_state.Call("Fade");
		Assert.Contains("ожид", Detail("free.C:"));
		Free(45);
		Assert.Empty(_state.Events);
		var stamp = Get(Slot("free.C:"), "MeasuredAt");
		for (var i = 0; i < 1445; i++)
		{
			R.Space = new();
			Tick("ShowFreeSpace", 60000);
		}
		Assert.Contains(";free.C:;;ГБ;;dead;", Csv);
		Assert.Equal(stamp, Get(Slot("free.C:"), "MeasuredAt"));
		Assert.Equal(Guid.Empty, Get(Slot("free.C:"), "Guid"));
		Config.For("free.D:").Enabled = false;
		R.Space = new() { ("D:", 90, 100) };
		Tick("ShowFreeSpace");
		Assert.NotEqual(Guid.Empty, Get(Slot("free.D:"), "Guid"));
		Free(45);
		Assert.Equal(2, _state.Events.Count);
		Assert.Contains("снова", _state.Events[1].Text);
	}

	[Fact]
	public void LowSpaceAndLongCaptionsKeepTheReasonInTheBalloon()
	{
		var settings = Config.For("free.C:");
		settings.Required = true;
		settings.Label = new string('x', 256);
		Free(0.18);
		Assert.Equal("<1", Get(Slot("free.C:"), "LastText"));
		Assert.Contains("МБ", Assert.Single(_state.Events).Text);
		Assert.Contains(";0.18;ГБ;", Csv);
		Free(null);
		Free(0);
		Assert.Equal("0", Get(Slot("free.C:"), "LastText"));
		Assert.Contains("пропали", _state.Events[1].Text);
		Assert.Contains("снова", _state.Events[2].Text);
		Assert.All(_state.Events, e => Assert.True(e.Text.Length <= 255));
	}

	[Fact]
	public void RequiredVolumesHavePriorityAndOverflowIsNamed()
	{
		foreach (var id in new[] { "free.D:", "free.E:", "free.F:" }) Config.For(id).Enabled = false;
		Config.For("free.E:").Required = true;
		R.Space = new() { ("C:", 90, 100), ("D:", 90, 100), ("E:", 1, 100) };
		Tick("ShowFreeSpace");
		Assert.NotEqual(Guid.Empty, Get(Slot("free.E:"), "Guid"));
		Config.For("free.F:").Required = true;
		R.Space.Add(("F:", 2, 100));
		Tick("ShowFreeSpace");
		Assert.Equal(Alarm.Critical, Level("worst"));
		Assert.Equal(Guid.Empty, Get(Slot("free.F:"), "Guid"));
		var summary = (string)_state.Call("SummaryText", true);
		Assert.Contains("F:", summary);
		Assert.Contains("без значка", summary);
		Assert.Contains("ещё", Detail("worst"));
	}

	[Fact]
	public void MinutesAndGigabytesHaveIndependentHysteresis()
	{
		Config.For("free.C:").CritGb = 10;
		Free(12, 160);
		Free(10, 160);
		Free(12, 160);
		Assert.Equal(Alarm.Warning, Level("free.C:"));
		Free(10, 160);
		Assert.Equal(2, _state.Events.Count);
		Ups(2, 10, 27);
		Ups(2, 4, 27);
		Ups(2, 6, 27);
		Assert.Equal(Alarm.Warning, Level("ups"));
		Ups(2, 4, 27);
		Assert.Equal(4, _state.Events.Count);
		Ups(2, 4, 25);
		Ups(2, 6, 27);
		Assert.Equal(Alarm.Critical, Level("ups"));
	}

	[Fact]
	public void PartialUpsRepliesDoNotProveRecovery()
	{
		Ups(3, 15);
		Assert.Single(_state.Events);
		Assert.Equal(2, _state.Events[0].Text.Split("93").Length);
		Ups(1, 15);
		Assert.Equal(Alarm.Critical, Level("worst"));
		Ups(3, 15);
		Assert.Single(_state.Events);
		Ups(2, 15);
		Ups(2, 4.8);
		Assert.Contains("4 мин 48 с", _state.Events.Last().Text);
		Assert.Contains("меньше 5", _state.Events.Last().Text);
		Ups(2, null);
		Assert.Equal(Alarm.Critical, Level("ups"));
		Ups(2, 5.1);
		Assert.Equal(Alarm.Critical, Level("ups"));
		Ups(2, 5.5);
		Assert.Equal(Alarm.Normal, Level("ups"));
		Ups(2, 15, null);
		Assert.Contains("от сети", Detail("ups"));
		Assert.DoesNotContain("нет ответа", Detail("ups"));
	}

	[Fact]
	public void UnknownLinkKeepsTrafficWithoutScoringOrRepeatingTheAlarm()
	{
		Config.For("net.LAN").NotifyOnCritical = true;
		foreach (int link in new[] { 100, 0, 100 })
		{
			R.Nets = new() { ("LAN", 92.5, 0, link) };
			Tick("ShowNetwork");
			if (link == 0)
			{
				Assert.Contains(";net.LAN;740;Мбит/с;;ok;", Csv);
				Assert.NotEqual("ок", Get(Slot("worst"), "LastText"));
			}
		}
		Assert.Single(_state.Events);
		Assert.Equal(Alarm.Critical, Level("net.LAN"));
	}

	[Fact]
	public void ResumeDoesNotClearAPendingCriticalReading()
	{
		Free(1);
		Tick("ShowFreeSpace", 180000);
		Assert.Equal(Alarm.Critical, Level("worst"));
		Assert.Contains("ожид", Detail("worst"));
		Assert.Contains(";stale;", Csv.Split('\n').Single(s => s.Contains(";worst;")));
		Free(1);
		Assert.Single(_state.Events);
	}

	[Theory]
	[InlineData(96, 100)]
	[InlineData(1, 9)]
	public void WearInformationSurvivesPartialRepliesButNotReplacement(int wear, int spare)
	{
		foreach (var serial in new[] { "A", "A", "A", "B" })
		{
			bool partial = _tick is 1 or 3;
			R.Disks = new() { new DiskReading("X", 37, partial ? null : wear, partial ? null : spare) { Serial = serial } };
			Tick("ShowDisks");
			Assert.Equal(serial == "A" ? Alarm.Critical : Alarm.Normal, Level("worst"));
		}
		Assert.Single(_state.Events);
	}

	[Fact]
	public void SmartVerdictIsNotReplacedByATemperatureOrSleep()
	{
		string json = "";
		var hdd = new HddSensor(new ToolSettings { Smartctl = typeof(HddSensor).Assembly.Location },
			args => args.StartsWith("-j --scan", StringComparison.Ordinal)
				? """{"devices":[{"type":"csmi","name":"/dev/csmi0,0"}]}""" : json);
		Set(hdd, "_safe", (bool?)true);
		string Read(string value) { json = value; return Assert.Single(hdd.ReadAll()).Health; }
		const string failed = """{"serial_number":"A","smart_status":{"passed":false}}""";
		const string temp = """{"serial_number":"A","temperature":{"current":37}}""";
		Assert.True(HddSensor.Failing(Read(failed)));
		Assert.True(HddSensor.Failing(Read(temp)));
		Assert.True(HddSensor.Failing(Read("""{"power_mode":{"name":"STANDBY"}}""")));
		Assert.False(HddSensor.Failing(Read("""{"serial_number":"A","smart_status":{"passed":true}}""")));
		Read(failed);
		Assert.False(HddSensor.Failing(Read(temp.Replace("A", "B"))));
	}

	[Fact]
	public void CsvFormatChangeNeverOverwritesAnExistingBackup()
	{
		var dir = Directory.CreateTempSubdirectory("TrayMon-");
		try
		{
			Set(_state.App, "_dry", true);
			var file = Path.Combine(dir.FullName, "data.csv");
			File.WriteAllText(file, "previous");
			File.WriteAllText(file + ".old", "oldest");
			var type = typeof(TrayApp).GetNestedType("LogBatch", BindingFlags.NonPublic);
			_state.Call("EnqueueLog", Activator.CreateInstance(type, file, 1000L, "row\n"));
			Assert.Equal("oldest", File.ReadAllText(file + ".old"));
			Assert.Equal("previous", File.ReadAllText(file + ".old.1"));
			Assert.Contains(";level", File.ReadAllText(file));
			Assert.Equal(file, Get(_state.App, "_logSucceededPath"));
		}
		finally { dir.Delete(recursive: true); }
	}
}
