using System.Collections;
using System.Drawing;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.AccessControl;
using System.Security.Principal;
using TrayMon;
using Xunit;

namespace TrayMon.Tests;

/// <summary>Real tray state transitions without opening sensors, windows or the Windows log.</summary>
internal sealed class TrayState
{
	private const BindingFlags Instance = BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public;
	internal readonly TrayApp App = (TrayApp)RuntimeHelpers.GetUninitializedObject(typeof(TrayApp));
	internal readonly Readings Readings = new();
	internal readonly Config Config;
	internal long Now = 1_000_000;
	internal readonly List<(string Text, bool Critical)> Events = new();

	internal TrayState(Config config = null)
	{
		Config = config ?? new Config();
		Set(App, "_config", Config);
		Set(App, "_r", Readings);
		Set(App, "_dry", true);
		Set(App, "_intervalMs", 2000);
		foreach (var name in new[] { "_slots", "_order", "_journal", "_neverExpected", "_logQueue", "_pendingBalloons" })
		{
			var field = typeof(TrayApp).GetField(name, Instance);
			field.SetValue(App, Activator.CreateInstance(field.FieldType));
		}
		App.ReadClock = () => Now;
		App.NotificationSink = (text, critical) => Events.Add((text, critical));
	}

	internal static object Get(object owner, string name) => owner.GetType().GetField(name, Instance).GetValue(owner);
	internal static void Set(object owner, string name, object value) => owner.GetType().GetField(name, Instance).SetValue(owner, value);
	internal object Call(string method, params object[] args) => typeof(TrayApp).GetMethod(method, Instance).Invoke(App, args);
	internal object Slot(string id, string metric = "CpuMetric")
	{
		var definition = typeof(TrayApp).GetField(metric, BindingFlags.Static | BindingFlags.NonPublic).GetValue(null);
		return Call("Slot", id, definition, Guid.NewGuid(), null);
	}
	internal object Find(string id) => ((IDictionary)Get(App, "_slots"))[id];
}

public sealed class RegressionTests
{
	[Fact]
	public void SummarySkipsAReadingWhoseFamilyStoppedBeforeAssigningItsLevel()
	{
		var state = new TrayState();
		var source = state.Slot("cpu");
		state.Call("Record", source, 80d, 80d, "%", state.Now);
		// Tick still calls ShowWorst if a family throws between Record and Show.
		state.Call("ShowWorst");
		var summary = state.Find("worst");
		Assert.Equal(-1L, TrayState.Get(summary, "SeenTick"));
		Assert.Null(TrayState.Get(summary, "LastValue"));
		state.Call("Show", source, "80", 80d, "", "", null);
		state.Call("ShowWorst");
		Assert.Same(source, TrayState.Get(state.App, "_worstSource"));
		Assert.Equal(Alarm.Warning, TrayState.Get(summary, "Level"));
	}

	[Fact]
	public void MissingTrayGuidsLeaveSettingsAloneUntilTheNextTick()
	{
		var state = new TrayState();
		var slot = state.Slot("free.Z:", "FreeMetric");
		TrayState.Set(slot, "Guid", Guid.Empty);
		state.Call("EnsureSomethingVisible");
		Assert.Empty(state.Config.Icons);
		Assert.NotNull(TrayState.Get(state.App, "_lastTickError"));
	}

	[Fact]
	public void RaidRediscoveryForgetsRemovedPortsButKeepsSleepingPresentDisks()
	{
		var stage = 0;
		var hdd = new HddSensor(new ToolSettings { Smartctl = typeof(HddSensor).Assembly.Location }, args =>
		{
			if (args.StartsWith("-j --scan", StringComparison.Ordinal))
				return stage == 1
					? """{"devices":[{"name":"/dev/csmi0,1","type":"csmi"}]}"""
					: """{"devices":[{"name":"/dev/csmi0,0","type":"csmi"},{"name":"/dev/csmi0,1","type":"csmi"}]}""";
			if (stage > 0) return """{"power_mode":{"name":"STANDBY"}}""";
			return args.EndsWith("/dev/csmi0,0", StringComparison.Ordinal)
				? """{"model_name":"Disk A","serial_number":"A","temperature":{"current":30}}"""
				: """{"model_name":"Disk B","serial_number":"B","temperature":{"current":35}}""";
		});
		TrayState.Set(hdd, "_safe", (bool?)true);
		Assert.Equal(2, hdd.ReadAll().Count);
		stage = 1;
		hdd.Rediscover();
		Assert.Equal("B", Assert.Single(hdd.ReadAll()).Serial);
		Assert.Single((IDictionary)TrayState.Get(hdd, "_lastAwake"));
		stage = 2;
		hdd.Rediscover();
		var present = Assert.Single(hdd.ReadAll());
		Assert.Equal("B", present.Serial);
		Assert.True(present.Asleep);
		Assert.Equal(1, hdd.AsleepUnseen);
	}

	[Fact]
	public void SnmpCanDropFourUnsupportedOidsAndReadTheRemainingGaugeAfterRediscovery()
	{
		var counts = new List<int>();
		var ups = new UpsSensor(new UpsSettings(), requested =>
		{
			counts.Add(requested.Count);
			return requested.Count > 1
				? new UpsSensor.SnmpReply { Error = 2, ErrorIndex = 2 }
				: new UpsSensor.SnmpReply { Vars = new() { [requested[0]] = (0x42, new byte[] { 100 }) } };
		});
		var readings = new Readings();
		for (var pass = 0; pass < 2; pass++)
		{
			ups.Rediscover();
			ups.Read(readings);
			Assert.True(readings.Ups.Answered);
			Assert.Equal(100d, readings.Ups.Charge);
			Assert.Contains("4 из пяти", ups.LastError);
		}
		Assert.Equal(new[] { 5, 4, 3, 2, 1, 5, 4, 3, 2, 1 }, counts);
	}

	[Fact]
	public void SnmpWithNoSupportedOidsStopsAfterFiveRequestsAndClearsTheReading()
	{
		var calls = 0;
		var ups = new UpsSensor(new UpsSettings(), requested =>
		{
			calls++;
			return new UpsSensor.SnmpReply { Error = 2, ErrorIndex = 1 };
		});
		var readings = new Readings { Ups = new UpsReading { Answered = true, Charge = 100 } };
		ups.Read(readings);
		Assert.Equal(5, calls);
		Assert.False(readings.Ups.Answered);
		Assert.Null(readings.Ups.Charge);
		Assert.Contains("ошибку SNMP 2", ups.LastError);
	}

	[Theory]
	[InlineData("PASSED", false, Alarm.Normal)]
	[InlineData("FAILING_NOW", false, Alarm.Critical)]
	[InlineData("PASSED", true, Alarm.Normal)]
	public void AnsweringRaidDiskWithoutTemperatureRemainsAlive(string health, bool asleep, int level)
	{
		var state = new TrayState();
		TrayState.Set(state.App, "_raidPool", new GuidPool("test", "disk.raid", new[] { Guid.NewGuid() }));
		state.Config.For("disk.raid.A").Required = true;
		state.Readings.RaidDisks = new() { new RaidDisk("Disk A", null, "A", health) { Asleep = asleep } };
		state.Readings.RaidAt = state.Now;
		TrayState.Set(state.App, "_raidVersion", 1);
		for (long tick = 1; tick <= 2; tick++)
		{
			TrayState.Set(state.App, "_tick", tick);
			state.Call("ShowRaidDisks");
			var slot = state.Find("disk.raid.A");
			Assert.Equal(tick, TrayState.Get(slot, "SeenTick"));
			state.Call("Fade");
			Assert.False((bool)TrayState.Get(slot, "Dead"));
			Assert.Equal(level, TrayState.Get(slot, "Level"));
			Assert.Contains(asleep ? "спит" : "температуры нет", (string)TrayState.Get(slot, "LastDetail"));
		}
	}

	[Theory]
	[InlineData(999, "999", false)]
	[InlineData(1000, "1.0", true)]
	[InlineData(1024, "1.0", true)]
	[InlineData(1536, "1.5", true)]
	public void FreeSpaceUsesBinaryConversionAndSwitchesToCompactUnitsAtAThousand(double freeGb, string text, bool inTb)
	{
		var state = new TrayState();
		TrayState.Set(state.App, "_freePool", new GuidPool("test", "free", new[] { Guid.NewGuid() }));
		state.Readings.Space = new() { ("C:", freeGb, 10000) };
		state.Readings.SpaceAt = state.Now;
		TrayState.Set(state.App, "_tick", 1L);
		state.Call("ShowFreeSpace");
		var slot = state.Find("free.C:");
		Assert.Equal(text, TrayState.Get(slot, "LastText"));
		Assert.Equal(inTb ? "ТБ" : null, TrayState.Get(slot, "DisplayUnit"));
	}

	[Theory]
	[InlineData(false)]
	[InlineData(true)]
	public void RaidPartialFailureSurvivesOtherAnswersAndClearsAfterRecovery(bool failureFirst)
	{
		var recover = false;
		var scans = 0;
		var tools = new ToolSettings { Smartctl = typeof(HddSensor).Assembly.Location };
		var hdd = new HddSensor(tools, args =>
		{
			if (args.StartsWith("-j --scan", StringComparison.Ordinal))
			{
				scans++;
				return """{"devices":[{"name":"/dev/csmi0,0","type":"csmi"},{"name":"/dev/csmi0,1","type":"csmi"}]}""";
			}
			var first = args.EndsWith("/dev/csmi0,0", StringComparison.Ordinal);
			if (!recover && first == failureFirst) return "not JSON";
			return first
				? """{"model_name":"Disk A","serial_number":"A","temperature":{"current":30}}"""
				: """{"model_name":"Disk B","serial_number":"B","temperature":{"current":35}}""";
		});
		TrayState.Set(hdd, "_safe", (bool?)true);
		Assert.Single(hdd.ReadAll());
		Assert.Contains("не JSON", hdd.LastError);
		recover = true;
		Assert.Equal(2, hdd.ReadAll().Count);
		Assert.Null(hdd.LastError);
		Assert.Equal(1, scans);
	}

	[Theory]
	[InlineData(Alarm.Normal)]
	[InlineData(Alarm.Warning)]
	[InlineData(Alarm.Critical)]
	public void RequiredRecoveryEmitsExactlyOneEventEvenWhenCriticalNotificationsAreOff(int level)
	{
		var state = new TrayState();
		var slot = state.Slot("cpu");
		TrayState.Set(slot, "Settings", new IconSettings { Required = true, NotifyOnCritical = false });
		TrayState.Set(slot, "Level", Alarm.Dead);
		TrayState.Set(state.App, "_dry", false);
		state.Call("NoteLevelChange", slot, level);
		state.Call("NoteLevelChange", slot, level);
		var notification = Assert.Single(state.Events);
		Assert.Contains("данные снова есть", notification.Text);
		Assert.Equal(level == Alarm.Critical, notification.Critical);
	}

	[Fact]
	public void SummaryRetainsTheSourceLevelThroughRepaintAndReload()
	{
		var state = new TrayState();
		var cpu = state.Slot("cpu");
		TrayState.Set(cpu, "Severity", (double?)82.5);
		TrayState.Set(cpu, "Level", Alarm.Critical);
		TrayState.Set(cpu, "SeenTick", 0L);
		state.Call("ShowWorst");
		var worst = state.Find("worst");
		Assert.Equal(Alarm.Critical, TrayState.Get(worst, "Level"));
		void Repaint() => state.Call("Push", worst, TrayState.Get(worst, "LastText"), TrayState.Get(worst, "LastSeverity"), null);
		Repaint();
		state.Call("ApplySettings");
		Assert.Equal(Alarm.Critical, TrayState.Get(worst, "Level"));
		var settings = (IconSettings)TrayState.Get(worst, "Settings");
		// Do not mutate the shared default settings.
		settings = new IconSettings { Alerts = false };
		TrayState.Set(worst, "Settings", settings);
		Repaint();
		Assert.Equal(Alarm.Normal, TrayState.Get(worst, "Level"));
		settings.Alerts = true;
		settings.Enabled = false;
		Repaint();
		settings.Enabled = true;
		Repaint();
		Assert.Equal(Alarm.Critical, TrayState.Get(worst, "Level"));
	}

	[Fact]
	public void UpsUnknownConditionDoesNotAnnounceRecoveryOrEraseTheWarning()
	{
		var state = new TrayState();
		var ups = new UpsSensor(new UpsSettings());
		TrayState.Set(ups, "<Present>k__BackingField", true);
		TrayState.Set(state.App, "_ups", ups);
		var slot = state.Slot("ups", "UpsMetric");
		TrayState.Set(slot, "Settings", new IconSettings { Enabled = false, NotifyOnCritical = true });
		TrayState.Set(state.App, "_dry", false);
		void Read(int tick, UpsReading reading)
		{
			TrayState.Set(state.App, "_tick", (long)tick);
			TrayState.Set(state.App, "_upsVersion", tick);
			state.Readings.Ups = reading;
			state.Readings.UpsAt = state.Now;
			state.Call("ShowUps");
		}
		Read(1, new UpsReading { Answered = true, Charge = 100, Status = 6, NeedsNewBattery = true });
		Assert.Single(state.Events);
		Read(2, new UpsReading { Answered = true, Charge = 100, Status = 1 });
		Assert.True((bool)TrayState.Get(state.App, "_lastBypass"));
		Assert.True((bool)TrayState.Get(state.App, "_lastReplace"));
		Assert.Equal(Alarm.Warning, TrayState.Get(slot, "Level"));
		Assert.Contains("неизвестно", (string)TrayState.Get(slot, "LastDetail"));
		Assert.Single(state.Events);
		Read(3, new UpsReading { Answered = true, Charge = 100, Status = 2, NeedsNewBattery = false });
		Assert.Equal(2, state.Events.Count);
		Assert.Contains("вышел из байпаса", state.Events[1].Text);
		Assert.Contains("больше не просит", state.Events[1].Text);
	}

	[Theory]
	[InlineData(null, null)]
	[InlineData(0d, null)]
	[InlineData(1d, false)]
	[InlineData(2d, true)]
	[InlineData(3d, null)]
	public void OnlyKnownBatteryReplacementCodesProveACondition(double? code, bool? expected) =>
		Assert.Equal(expected, UpsSensor.ReplacementState(code));

	[Fact]
	public void RediscoveryDoesNotMutateAnInflightRequestOrRaidList()
	{
		var ups = new UpsSensor(new UpsSettings());
		var requested = (List<string>)TrayState.Get(ups, "_oids");
		requested.RemoveAt(1);
		var sent = requested.ToArray();
		ups.Rediscover();
		Assert.Equal(sent, requested);
		Assert.Equal(1, TrayState.Get(ups, "_rediscover"));
		var hdd = new HddSensor();
		var devices = new List<(string, string)> { ("fake", "csmi") };
		TrayState.Set(hdd, "_devices", devices);
		hdd.Rediscover();
		Assert.Same(devices, TrayState.Get(hdd, "_devices"));
	}

	[Fact]
	public void RediscoveryDuringASnmpReplyDropsTheOidOfTheActualRequest()
	{
		UpsSensor ups = null;
		var seen = new List<string[]>();
		ups = new UpsSensor(new UpsSettings(), requested =>
		{
			seen.Add(requested.ToArray());
			if (seen.Count == 1)
			{
				ups.Rediscover();
				return new UpsSensor.SnmpReply { Error = 2, ErrorIndex = 2 };
			}
			return new UpsSensor.SnmpReply { Vars = new() };
		});
		var oids = (List<string>)TrayState.Get(ups, "_oids");
		var capacity = oids[0];
		var status = oids[2];
		oids.Clear();
		oids.AddRange(new[] { capacity, status });
		ups.Read(new Readings());
		Assert.Equal(new[] { capacity, status }, seen[0]);
		Assert.Equal(new[] { capacity }, seen[1]);
		ups.Read(new Readings());
		Assert.Equal(5, seen[2].Length);
	}

	[Fact]
	public void DiskLossAndRestartPreserveEachOwnersSettingsAndGuid()
	{
		var config = new Config();
		config.For("disk.Model@A111").Label = "first";
		config.For("disk.Model@B222").Warn = 55;
		// Ambiguous historical entries remain available, but cannot configure a new owner.
		config.For("disk.Model").Label = "legacy";
		config.For("disk.Model").Required = true;
		var state = new TrayState(config);
		Assert.False((bool)state.Call("Expect", "disk.Model"));
		void Setup(TrayState current) => TrayState.Set(current.App, "_diskPool",
			new GuidPool("test", "disk", Enumerable.Range(1, 4).Select(i => new Guid(i, 0, 0, new byte[8])).ToArray(), (IGuidStore)current.App));
		Setup(state);
		DiskReading Disk(string serial) => new("Model", 40, null, null) { Serial = serial };
		void Publish(TrayState current, params DiskReading[] disks)
		{
			current.Readings.Disks = disks.ToList();
			current.Readings.DisksAt = state.Now;
			TrayState.Set(current.App, "_disksVersion", (int)TrayState.Get(current.App, "_disksVersion") + 1);
			current.Call("ShowDisks");
		}
		Publish(state, Disk("A111"), Disk("B222"));
		var a = state.Find("disk.Model@A111");
		var b = state.Find("disk.Model@B222");
		var aGuid = TrayState.Get(a, "Guid");
		var bGuid = TrayState.Get(b, "Guid");
		Publish(state, Disk("B222"));
		Assert.Equal(bGuid, TrayState.Get(state.Find("disk.Model@B222"), "Guid"));
		Assert.Equal(55, ((IconSettings)TrayState.Get(b, "Settings")).Warn);
		Publish(state, Disk("B222"), Disk("A111"));
		Assert.Equal(aGuid, TrayState.Get(a, "Guid"));
		Assert.Equal("first", ((IconSettings)TrayState.Get(a, "Settings")).Label);
		var restarted = new TrayState(config);
		Setup(restarted);
		Publish(restarted, Disk("B222"));
		Assert.Equal(bGuid, TrayState.Get(restarted.Find("disk.Model@B222"), "Guid"));
		Assert.Equal("legacy", config.Get("disk.Model").Label);
	}

	[Fact]
	public void PublicSnapshotNeverReadsOrCopiesLabelsIdentifiersOrFreeText()
	{
		var state = new TrayState();
		var secrets = new[] { "Private rack customer Q7", "AQ", @"X:\private\customer", "owner\\operator", "198.51.100.73", "SERIAL-ZYX" };
		foreach (var secret in secrets)
		{
			var slot = state.Slot("disk." + secret, "DiskMetric");
			TrayState.Set(slot, "Settings", new IconSettings { Label = secret });
			TrayState.Set(slot, "DefaultLabel", secret);
			TrayState.Set(slot, "LastDetail", secret);
			TrayState.Set(slot, "LastUnit", secret);
			TrayState.Set(slot, "LastText", secret);
			TrayState.Set(slot, "LastValue", (double?)42);
		}
		var text = state.App.PublicDiagnostics();
		Assert.All(secrets, secret => Assert.DoesNotContain(secret, text));
		Assert.Contains("42 °C", text);
		Assert.Contains("отрисовок", text);
	}

	[Fact]
	public void UncheckedExternalPathsRefuseUnlessTheInstallIsProvenWritable()
	{
		var safe = new Autostart.PathCheck(false, null, null);
		var unknown = new Autostart.PathCheck(false, null, "ACL or final-path resolution failed");
		var writable = new Autostart.PathCheck(true, "test-account", null);
		Assert.NotNull(Autostart.ExternalRefusal(safe, unknown));
		Assert.NotNull(Autostart.ExternalRefusal(unknown, safe));
		Assert.NotNull(Autostart.ExternalRefusal(safe, writable));
		Assert.Null(Autostart.ExternalRefusal(safe, safe));
		Assert.Null(Autostart.ExternalRefusal(writable, unknown));
	}

	[Fact]
	public void InstallationChecksDeleteOnTheAncestorItself()
	{
		const AccessControlSections access = AccessControlSections.Access;
		using var current = WindowsIdentity.GetCurrent();
		var users = new SecurityIdentifier(WellKnownSidType.BuiltinUsersSid, null);
		var parent = Directory.CreateTempSubdirectory("traymon-acl-");
		try
		{
			var install = parent.CreateSubdirectory("install");
			var parentBefore = parent.GetAccessControl(access).GetSecurityDescriptorSddlForm(access);
			var installBefore = install.GetAccessControl(access).GetSecurityDescriptorSddlForm(access);
			var readOnly = $"D:P(A;;0x1200a9;;;{current.User.Value})";
			try
			{
				SetDacl(parent, readOnly);
				SetDacl(install, readOnly);
				var baseline = Autostart.CheckFolder(install.FullName);
				Assert.Null(baseline.Error);

				SetDacl(parent, $"{readOnly}(A;OICIIO;SD;;;{users.Value})");
				Assert.Equal(baseline, Autostart.CheckFolder(install.FullName));

				SetDacl(parent, $"{readOnly}(A;;SD;;;{users.Value})");
				var result = Autostart.CheckFolder(install.FullName);
				Assert.Null(result.Error);
				Assert.True(result.Writable);
				Assert.EndsWith(parent.FullName, result.Who);
			}
			finally
			{
				SetDacl(parent, parentBefore);
				SetDacl(install, installBefore);
			}
		}
		finally
		{
			parent.Delete(recursive: true);
		}

		static void SetDacl(DirectoryInfo dir, string sddl)
		{
			var acl = new DirectorySecurity();
			acl.SetSecurityDescriptorSddlForm(sddl, access);
			dir.SetAccessControl(acl);
		}
	}

	[Fact]
	public void OneLostGpuRecoversWhileItsHealthyNeighbourKeepsAnswering()
	{
		long now = 0;
		var restarts = 0;
		var restored = false;
		GpuReading Card(string key, bool lost) => new(0, key, lost ? null : 20, lost ? null : 40, null, null, null, 0, 0)
			{ Key = key, LoadCode = lost ? 15 : 0, MemCode = lost ? 15 : 0, TempCode = lost ? 15 : 0 };
		using var gpu = new GpuSensor(() => new() { Card("A", !restored), Card("B", false) },
			() => { restarts++; }, () => now);
		var r = new Readings();
		for (var i = 0; i < 20; i++) { gpu.Read(r); now += 4000; }
		Assert.Equal(2, restarts);
		Assert.Equal("B", r.Gpus[1].Key);
		restored = true;
		gpu.Read(r);
		Assert.Equal(20, r.Gpus[0].Load);
		for (var i = 0; i < 20; i++) { now += 4000; gpu.Read(r); }
		Assert.Equal(2, restarts);
	}

	[Fact]
	public void ZeroRpmPolicyPairsEachFansDutyWithItsOwnTachometer()
	{
		Assert.False(GpuSensor.DrivenStop(0, 0) || GpuSensor.DrivenStop(1200, 40));
		Assert.True(GpuSensor.DrivenStop(0, 40) || GpuSensor.DrivenStop(1200, 0));
		Assert.False(GpuSensor.DrivenStop(0, null));
		Assert.False(GpuSensor.DrivenStop(null, 40));
	}

	[Fact]
	public void RightClickSettingsDoesNotToggleTheVisibilityCheckbox()
	{
		var calls = 0;
		using var context = new System.Windows.Forms.ContextMenuStrip();
		using var item = new VisibilityItem("hidden source", () => calls++) { CheckOnClick = true };
		context.Items.Add(item);
		var flags = BindingFlags.Instance | BindingFlags.NonPublic;
		var down = typeof(System.Windows.Forms.ToolStripItem).GetMethod("HandleMouseDown", flags);
		var up = typeof(System.Windows.Forms.ToolStripItem).GetMethod("HandleMouseUp", flags);
		// A prior left press makes WinForms accept right-clicks on context-menu items.
		down.Invoke(item, new object[] { new System.Windows.Forms.MouseEventArgs(System.Windows.Forms.MouseButtons.Left, 1, 0, 0, 0) });
		var right = new System.Windows.Forms.MouseEventArgs(System.Windows.Forms.MouseButtons.Right, 1, 0, 0, 0);
		down.Invoke(item, new object[] { right });
		up.Invoke(item, new object[] { right });
		Assert.False(item.Checked);
		Assert.Equal(1, calls);
	}

	[Fact]
	public void CallbackCoordinatesPreserveNegativeMonitorPositions() =>
		Assert.Equal(new Point(-1200, -80), TrayValueIcon.CallbackPoint(new IntPtr(unchecked((int)0xffb0fb50))));

	[Fact]
	public void UnavailableNumberClearsTheCurrentReadingAndKeepsTheProofOfState()
	{
		var state = new TrayState();
		var slot = state.Slot("ups", "UpsMetric");
		TrayState.Set(state.App, "_tick", 1L);
		state.Call("Record", slot, 80d, 20d, "%", state.Now);
		state.Now += 30_000;
		TrayState.Set(state.App, "_tick", 2L);
		state.Call("Record", slot, null, 100d, "%", state.Now);
		Assert.Null(TrayState.Get(slot, "LastValue"));
		Assert.Equal(100d, TrayState.Get(slot, "Severity"));
		Assert.Equal(state.Now, TrayState.Get(slot, "StatsStamp"));
		Assert.Contains("ИБП 1: — %", state.App.PublicDiagnostics());
	}

	[Fact]
	public void APreSleepSnapshotStaysStaleEvenIfItsReaderHasALongPollPeriod()
	{
		var state = new TrayState();
		TrayState.Set(state.App, "_lastTickAt", state.Now);
		var old = state.Now;
		state.Now += 120_000;
		state.Call("NoticeSleep");
		Assert.Equal(true, TrayState.Get(state.App, "_catchUp"));
		Assert.Equal(false, state.Call("Fresh", old, 600_000));
		Assert.Equal(true, state.Call("Fresh", state.Now, 600_000));
	}

	[Fact]
	public void CloseAndLowThresholdsReleaseAtTheirOwnBoundary()
	{
		Assert.Equal(Alarm.Critical, Alarm.LevelOf(Alarm.Critical, 83, 84, 85, true));
		Assert.Equal(Alarm.Warning, Alarm.LevelOf(Alarm.Critical, 82, 84, 85, true));
		Assert.Equal(Alarm.Normal, Alarm.LevelOf(Alarm.Warning, 0, 1, 85, true));
	}

	[Fact]
	public void UpsSleepAndRestartAreNotProofThatMainsReturned()
	{
		foreach (var status in new[] { 5, 7, 8, 11 })
			Assert.Null(new UpsReading { Status = status }.OnBattery);
		Assert.True(new UpsReading { Status = 3 }.OnBattery);
		Assert.False(new UpsReading { Status = 2 }.OnBattery);
	}

	[Fact]
	public void OverflowDoesNotCountADeviceMissingFromTheNextSnapshot()
	{
		var id = Guid.NewGuid();
		var pool = new GuidPool("test", "disk", new[] { id });
		Assert.Equal(id, pool.For("retained"));
		Assert.Null(pool.For("refused"));
		Assert.Equal(1, pool.Refused);
		pool.BeginSample();
		Assert.Equal(0, pool.Refused);
	}

	[Fact]
	public void RestartRetainsPresentOwnersBeforeConsideringTheNewArrival()
	{
		var store = new Config();
		var ids = Enumerable.Range(0, 4).Select(_ => Guid.NewGuid()).ToArray();
		var first = new GuidPool("test", "disk", ids, store);
		var old = new[] { "A", "B", "C", "D" };
		for (var i = 0; i < old.Length; i++) Assert.Equal(ids[i], first.For(old[i]));
		var again = new GuidPool("test", "disk", ids, store);
		foreach (var key in new[] { "C", "B", "A" }) again.Remember(key);
		Assert.Equal(ids[3], again.For("0"));
		for (var i = 0; i < 3; i++) Assert.Equal(ids[i], again.For(old[i]));
	}

	[Fact]
	public void PartialRaidRepliesKeepKnownHealthAcrossPorts()
	{
		var one = new RaidDisk("Disk", 42, "S", "");
		var two = new RaidDisk("Disk", null, "S", "FAILING_NOW");
		foreach (var order in new[] { new[] { one, two }, new[] { two, one } })
		{
			var reply = Assert.Single(HddSensor.Distinct(order.Select(d => (d.Serial, d)).ToList()));
			Assert.Equal(42, reply.Temp);
			Assert.Equal("FAILING_NOW", reply.Health);
		}
		Assert.NotEqual(new RaidDisk("Disk", 42, "", "") { Port = "csmi/p0" }.SourceKey,
						new RaidDisk("Disk", 42, "0", "").SourceKey);
	}

	[Fact]
	public void DirectDiskNamesWithSharedPrefixDoNotTransferWear()
	{
		var first = new DiskReading("SSD X", 50, null, null);
		var second = new DiskReading("SSD X PRO", 72, 98, null);
		Assert.Equal(new[] { first, second }, Program.Merge(new() { first }, new() { second }));
	}


	[Fact]
	public void CsvWriterDrainsAFullQueueAndKeepsEachBatchDestination()
	{
		var folder = Directory.CreateTempSubdirectory("TrayMon-Csv-");
		try
		{
			var state = new TrayState();
			var first = Path.Combine(folder.FullName, "first.csv");
			var second = Path.Combine(folder.FullName, "second.csv");
			var batchType = typeof(TrayApp).GetNestedType("LogBatch", BindingFlags.NonPublic);
			object Batch(string destination, string row) => Activator.CreateInstance(batchType, destination, 1024L, row);
			var queue = TrayState.Get(state.App, "_logQueue");
			var enqueue = queue.GetType().GetMethod("Enqueue");
			for (var i = 0; i < 4; i++) enqueue.Invoke(queue, new[] { Batch(i % 2 == 0 ? first : second, $"row-{i}\n") });
			state.Call("EnqueueLog", Batch(first, "discarded\n"));
			Assert.Equal(1, TrayState.Get(state.App, "_logDropped"));
			Assert.Equal(0, TrayState.Get(state.App, "_logWriting"));
			Assert.Contains("row-0", File.ReadAllText(first));
			Assert.DoesNotContain("row-1", File.ReadAllText(first));
			Assert.Contains("row-3", File.ReadAllText(second));
			Assert.DoesNotContain("discarded", File.ReadAllText(first));
		}
		finally { folder.Delete(recursive: true); }
	}

	[Fact]
	public void BusyRotationTargetKeepsTheOldFilesAndWritesTheBatchOnce()
	{
		var folder = Directory.CreateTempSubdirectory("TrayMon-Csv-");
		try
		{
			var state = new TrayState();
			var file = Path.Combine(folder.FullName, "trail.csv");
			const string header = "time;id;value;unit;severity;status;measured_at;level\n";
			var full = header + new string('x', 55);
			File.WriteAllText(file, full);
			File.WriteAllText(file + ".old", "legacy");
			File.WriteAllText(file + ".1", "in use");
			var type = typeof(TrayApp).GetNestedType("LogBatch", BindingFlags.NonPublic);
			using (File.OpenRead(file + ".1"))
				state.Call("EnqueueLog", Activator.CreateInstance(type, file, 100L, "next-row\n"));
			Assert.Equal(0, TrayState.Get(state.App, "_logFailed"));
			Assert.Equal(header + "next-row\n", File.ReadAllText(file));
			Assert.Equal("in use", File.ReadAllText(file + ".1"));
			Assert.Equal("legacy", File.ReadAllText(file + ".old"));
			Assert.Equal(full, File.ReadAllText(file + ".old.1"));
		}
		finally { folder.Delete(recursive: true); }
	}

	[Fact]
	public void FailedCsvRotationAndHeaderRepairLeaveOriginalsIntact()
	{
		var folder = Directory.CreateTempSubdirectory("TrayMon-Csv-");
		try
		{
			var state = new TrayState();
			var file = Path.Combine(folder.FullName, "trail.csv");
			var backup = file + ".old";
			const string header = "time;id;value;unit;severity;status;measured_at;level";
			var batchType = typeof(TrayApp).GetNestedType("LogBatch", BindingFlags.NonPublic);
			void Append() => state.Call("EnqueueLog", Activator.CreateInstance(batchType, file, 100L, "next-row\n"));
			File.WriteAllText(file, "legacy\n");
			Directory.CreateDirectory(backup);
			Append();
			Append();
			Assert.Equal("legacy\n", File.ReadAllText(file));
			Assert.Equal(2, TrayState.Get(state.App, "_logFailed"));
			Directory.Delete(backup);
			Append();
			Assert.StartsWith(header, File.ReadAllText(file));
			Assert.Equal("legacy\n", File.ReadAllText(backup));

			var full = header + "\n" + new string('x', 55);
			File.WriteAllText(file, full);
			Directory.CreateDirectory(file + ".1");
			Append();
			Assert.Equal(full, File.ReadAllText(file));
			Directory.Delete(file + ".1");
			Append();
			Assert.Equal(full, File.ReadAllText(file + ".1"));
			Assert.Equal(header + "\nnext-row\n", File.ReadAllText(file));
		}
		finally { folder.Delete(recursive: true); }
	}

	[Fact]
	public void AutostartConsentOnlyCoversTheCommandShownByTheMenu()
	{
		const string current = @"C:\Example\TrayMonR.exe";
		const string legacy = @"C:\Example\TrayMon.exe";
		var task = new FakeTask();
		task.Definition.Actions.Add(new FakeAction { Path = legacy });
		task.Definition.Triggers.Add(new FakeTrigger());
		Autostart.TaskState Inspect(string exe) =>
			Autostart.InspectTask(task, exe, user => user == "fixture", out _, out _);

		// Only the installer's explicit legacy path can identify the old binary as ours.
		Assert.Equal(Autostart.TaskState.Ours, Inspect(legacy));
		Assert.True(Autostart.CanEnable(Inspect(legacy), legacy, null));
		Assert.Equal(Autostart.TaskState.Foreign, Inspect(current));
		Assert.False(Autostart.CanEnable(Inspect(current), legacy, null));
		Assert.True(Autostart.CanEnable(Inspect(current), legacy, legacy));
		Assert.False(Autostart.CanEnable(Inspect(current), legacy, @"C:\Other\TrayMonR.exe"));
		Assert.False(Autostart.CanEnable(Autostart.TaskState.Broken, legacy, legacy));
		Assert.False(Autostart.CanEnable(Autostart.TaskState.Unreadable, legacy, legacy));
	}

	[Fact]
	public void WindowsTaskMetadataMustProveOwnershipBeforeRemoval()
	{
		var target = @"C:\Examples\TrayMon.exe";
		var task = new FakeTask();
		task.Definition.Actions.Add(new FakeAction { Path = target });
		task.Definition.Triggers.Add(new FakeTrigger());
		Autostart.TaskState State() => Autostart.InspectTask(task, target, user => user == "fixture", out _, out _);
		Assert.Equal(Autostart.TaskState.Ours, State());
		task.Definition.Actions[1].Arguments = "--once";
		Assert.Equal(Autostart.TaskState.Broken, State());
		Assert.False(Autostart.CanDelete(State()));
		task.Definition.Actions[1].Arguments = "";
		task.Definition.Actions.Add(new FakeAction { Path = target });
		Assert.False(Autostart.CanDelete(State()));
		task.Definition.Actions.RemoveAt(2);
		task.Definition.Triggers[1].UserId = "other";
		Assert.False(Autostart.CanDelete(State()));
		Assert.False(Autostart.CanDelete(Autostart.InspectTask(new object(), target, _ => true, out _, out _)));
	}

	public sealed class FakeTask
	{
		public bool Enabled => true;
		public FakeDefinition Definition { get; } = new();
	}
	public sealed class FakeDefinition
	{
		public FakeCollection<FakeAction> Actions { get; } = new();
		public FakeCollection<FakeTrigger> Triggers { get; } = new();
		public FakePrincipal Principal { get; } = new();
	}
	public sealed class FakeCollection<T>
	{
		private readonly List<T> _items = new();
		public int Count => _items.Count;
		public T this[int index] => _items[index - 1];
		public void Add(T item) => _items.Add(item);
		public void RemoveAt(int index) => _items.RemoveAt(index - 1);
	}
	public sealed class FakeAction
	{
		public int Type => 0;
		public string Path { get; init; }
		public string Arguments { get; set; }
	}
	public sealed class FakeTrigger
	{
		public int Type => 9;
		public bool Enabled => true;
		public string UserId { get; set; } = "fixture";
	}
	public sealed class FakePrincipal
	{
		public string UserId => "fixture";
		public int LogonType => 3;
		public int RunLevel => 1;
	}


	[Fact]
	public void BypassAndCriticalChargeShareOneEventAcrossSnapshotAndCsv()
	{
		var config = new Config();
		config.For("ups").Enabled = false;
		config.For("worst").Enabled = false;
		var state = new TrayState(config);
		var sensor = new UpsSensor(new UpsSettings(), _ => throw new InvalidOperationException());
		TrayState.Set(sensor, "<Present>k__BackingField", true);
		TrayState.Set(state.App, "_ups", sensor);
		TrayState.Set(state.App, "_dry", false);
		TrayState.Set(state.App, "_tick", 1L);
		state.Readings.UpsAt = state.Now;
		state.Readings.Ups = new UpsReading { Answered = true, Charge = 20, Status = 6 };
		state.Call("ShowUps");
		state.Call("ShowWorst");
		var notification = Assert.Single(state.Events);
		Assert.True(notification.Critical);
		Assert.Contains("байпас", notification.Text);
		Assert.Contains("ИБП 1", state.App.PublicDiagnostics());
		Assert.Contains(";ups;20;%;80.0;ok;", state.App.CsvRows(DateTimeOffset.UnixEpoch));
		Assert.Contains(";worst;", state.App.CsvRows(DateTimeOffset.UnixEpoch));

		TrayState.Set(state.App, "_tick", 2L);
		TrayState.Set(state.App, "_upsVersion", 2);
		state.Now += 30_000;
		state.Readings.UpsAt = state.Now;
		state.Readings.Ups = new UpsReading { Answered = true, Status = 3 };
		state.Call("ShowUps");
		state.Call("ShowWorst");
		Assert.Equal(2, state.Events.Count);
		Assert.Contains(";ups;;%;100.0;ok;", state.App.CsvRows(DateTimeOffset.UnixEpoch));
	}

	[Fact]
	public void StableSmallerGpuSetStopsRestartingAfterRediscovery()
	{
		var clock = 0L;
		var restarts = 0;
		var a = new GpuReading(0, "A", 10, 40, null, null, 10, 1, 10) { Key = "abcdef01" };
		var b = a with { Index = 1, Name = "B", Key = "abcdef02" };
		var cards = new List<GpuReading> { a, b };
		using var sensor = new GpuSensor(() => cards, () => restarts++, () => clock);
		var snapshot = new Readings();
		sensor.Read(snapshot);
		cards = new() { b };
		for (var i = 0; i < 5; i++)
		{
			clock += 60_000;
			sensor.Read(snapshot);
			Assert.Equal(b, Assert.Single(snapshot.Gpus));
		}
		Assert.Equal(1, restarts);
		cards = new() { a, b };
		sensor.Read(snapshot);
		cards = new() { a };
		sensor.Read(snapshot);
		Assert.Equal(2, restarts);
	}

	[Fact]
	public void CardRediscoveryContinuesWhileAnotherCardStillAnswers()
	{
		var clock = 0L;
		var restarts = 0;
		var lost = false;
		var cardA = new GpuReading(0, "A", 10, 40, null, null, 10, 1, 10) { Key = "abcdef01" };
		var cardB = cardA with { Index = 1, Name = "B", Key = "abcdef02" };
		var sensor = new GpuSensor(() => restarts == 1 ? new() { cardB } :
			new() { lost && restarts == 0 ? cardA with { LoadCode = 1, MemCode = 1, TempCode = 1 } : cardA, cardB },
			() => restarts++, () => clock);
		var snapshot = new Readings();
		sensor.Read(snapshot);
		lost = true;
		for (var i = 0; i < 3; i++) sensor.Read(snapshot);
		Assert.Equal(1, restarts);
		clock += 600_000;
		sensor.Read(snapshot);
		Assert.Equal(2, restarts);
		sensor.Read(snapshot);
		Assert.Equal(2, snapshot.Gpus.Count);
	}


	[Fact]
	public void TrayCleanupRequiresBothTheExecutableAndAnOwnedIconGuid()
	{
		const string executable = @"C:\Examples\TrayMon.exe";
		var owned = (Guid)typeof(TrayApp).GetField("CpuGuid", BindingFlags.Static | BindingFlags.NonPublic).GetValue(null);
		Assert.True(Autostart.MatchesTrayRegistration(executable, owned.ToByteArray(), executable));
		Assert.True(Autostart.MatchesTrayRegistration(executable, owned.ToString("B"), executable));
		Assert.False(Autostart.MatchesTrayRegistration(executable, Guid.Empty.ToString(), executable));
		Assert.False(Autostart.MatchesTrayRegistration(executable, null, executable));
		Assert.False(Autostart.MatchesTrayRegistration(@"C:\Other\TrayMon.exe", owned.ToString(), executable));
	}

}
