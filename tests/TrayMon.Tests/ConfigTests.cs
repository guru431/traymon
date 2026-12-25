using TrayMon;
using Xunit;

namespace TrayMon.Tests;

/// <summary>
/// TrayMon.json is a file the README invites people to edit by hand, and the program overwrites
/// it whole on the next menu click. Every one of these is a way settings were lost.
///
/// All of them touch the same real path (Config.Path is next to the assembly), so they live in
/// one class: xUnit runs tests within a class one at a time.
/// </summary>
public sealed class ConfigTests : IDisposable
{
	private readonly string _saved;
	private readonly string _savedBad;

	public ConfigTests()
	{
		// Anything already there belongs to somebody else; put it back afterwards.
		_saved = File.Exists(Config.Path) ? File.ReadAllText(Config.Path) : null;
		_savedBad = File.Exists(Config.Path + ".bad") ? File.ReadAllText(Config.Path + ".bad") : null;
		Clean();
	}

	public void Dispose()
	{
		Clean();
		if (_saved is not null) File.WriteAllText(Config.Path, _saved);
		if (_savedBad is not null) File.WriteAllText(Config.Path + ".bad", _savedBad);
	}

	private static IEnumerable<string> TempFiles() =>
		Directory.GetFiles(Path.GetDirectoryName(Config.Path), "TrayMon.json.*.tmp")
			.Append(Config.Path + ".tmp").Where(File.Exists);

	private static void Clean()
	{
		foreach (var path in TempFiles().Append(Config.Path).Append(Config.Path + ".bad"))
			if (File.Exists(path)) File.Delete(path);
	}

	[Fact]
	public void SharedConfigCasesRejectBadTypesButPreserveRecoverableSettings()
	{
		var cases = ParityTests.Cases;
		foreach (var sample in cases.GetProperty("reject").EnumerateArray())
		{
			File.WriteAllText(Config.Path, sample.GetRawText());
			Assert.NotNull(Config.Read().LoadError);
		}
		File.WriteAllText(Config.Path, cases.GetProperty("legacy").GetRawText());
		var legacy = Config.Read();
		Assert.Equal(4000, legacy.TickMs);
		Assert.False(legacy.Get("cpu").Alerts);
		var body = cases.GetProperty("typos").GetRawText();
		File.WriteAllText(Config.Path, body);
		var config = Config.Read();
		Assert.Null(config.LoadError);
		foreach (var field in new[] { "Theme", "Ink", "Stall", "Color" }) Assert.Contains(field, config.LoadNote);
		Assert.Null(config.Theme);
		Assert.Null(config.Get("cpu").Color);
		Assert.Null(config.Get("cpu").Ink);
		Assert.Null(config.Get("cpu").Stall);
		Assert.Equal(body, File.ReadAllText(Config.Path));
	}

	[Fact]
	public void InvalidIntervalsAndUnreachablePercentagesAreExplainedBeforeSaving()
	{
		File.WriteAllText(Config.Path, """
			{"TickMs":1000,"Ups":{"Port":0,"TimeoutMs":5},"Log":{"Enabled":true,"EverySeconds":15,"MaxMb":0},
			 "Icons":{"cpu":{"Warn":101,"Crit":110},"cpu.temp":{"Warn":101,"Crit":110},"net.demo":{"Crit":120}}}
			""");
		var config = Config.Read();
		Assert.Null(config.LoadError);
		Assert.True(config.Log.Enabled);
		foreach (var note in new[] { "TickMs → 2000", "Ups.Port → 161", "Ups.TimeoutMs → 1500",
			"Log.EverySeconds → 60", "Log.MaxMb → 32", "cpu — порог выше 100 %" })
			Assert.Contains(note, config.LoadNote);
		Assert.DoesNotContain("cpu.temp", config.LoadNote);
		Assert.DoesNotContain("net.demo", config.LoadNote);
		Assert.Equal(110, config.Get("cpu").Crit);
	}

	[Fact]
	public void MissingTrayGuidsLeaveSettingsAloneUntilTheNextTick()
	{
		var state = new TrayState();
		var slot = state.Slot("free.Z:", "FreeMetric");
		TrayState.Set(slot, "Guid", Guid.Empty);
		state.Call("EnsureSomethingVisible");
		Assert.Empty(state.Config.Icons);
		Assert.False(File.Exists(Config.Path));
		Assert.NotNull(TrayState.Get(state.App, "_lastTickError"));
	}

	[Fact]
	public void InitialReloadPreservesVisibilityAndOpeningCreatesTheCurrentFile()
	{
		var state = new TrayState();
		TrayState.Set(state.App, "_firstRun", true);
		state.Slot("cpu");
		state.Slot("uptime", "UptimeMetric");
		Assert.False((bool)state.Call("ReloadConfig", true));
		Assert.False(state.Config.Get("uptime").Enabled);
		Assert.True((bool)state.Call("PrepareConfigFile", new object[] { null }));
		Assert.False(Config.Read().Get("uptime").Enabled);
		File.WriteAllText(Config.Path, "{\"TickMs\":6000}");
		Assert.True((bool)state.Call("PrepareConfigFile", new object[] { null }));
		Assert.Equal(6000, Config.Read().TickMs);
	}

	[Fact]
	public void ReplacingThresholdsRescoresTheSameSampleBothWays()
	{
		var state = new TrayState();
		state.Readings.CpuLoad = 50;
		state.Call("ShowCore");
		state.Call("ShowWorst");
		foreach (var crit in new[] { 85, 45, 85 })
		{
			var settings = new Config();
			settings.For("cpu").Warn = 35;
			settings.For("cpu").Crit = crit;
			File.WriteAllText(Config.Path, System.Text.Json.JsonSerializer.Serialize(settings));
			Assert.True((bool)state.Call("ReloadConfig", true));
			var worst = state.Find("worst");
			Assert.Equal(crit == 45 ? Alarm.Critical : Alarm.Warning, TrayState.Get(worst, "Level"));
			Assert.Equal(Scale.Score(50, 35, crit), TrayState.Get(worst, "LastValue"));
			Assert.Contains(crit == 45 ? ";111;усл. ед.;111.0;ok;" : ";84.6;ok;", state.App.CsvRows(DateTimeOffset.UnixEpoch));
		}
	}

	[Fact]
	public void RestoringAutomaticTemperatureLimitsKeepsOtherSettings()
	{
		var state = new TrayState();
		const string id = "disk.Test@A";
		var settings = state.Config.For(id);
		settings.NotifyOnCritical = false;
		settings.Color = "#ABCDEF";
		settings.Warn = 55;
		settings.Crit = 65;
		TrayState.Set(state.App, "_diskPool", new GuidPool("test", "disk", new[] { Guid.NewGuid() }));
		void Sample(int crit)
		{
			state.Readings.DisksAt = ++state.Now;
			state.Readings.Disks = new() { new DiskReading("Test", 81, null, null) { Serial = "A", Limits = (crit - 5, crit) } };
			TrayState.Set(state.App, "_disksVersion", crit);
			state.Call("ShowDisks");
		}
		Sample(85);
		var slot = state.Find(id);
		state.Call("RestoreLimits", slot);
		var saved = Config.Read().Get(id);
		Assert.Null(saved.Warn);
		Assert.Null(saved.Crit);
		Assert.False(saved.NotifyOnCritical);
		Assert.Equal("#ABCDEF", saved.Color);
		Assert.Equal(Alarm.Warning, TrayState.Get(slot, "Level"));
		Sample(80);
		Assert.Equal(Alarm.Critical, TrayState.Get(slot, "Level"));
	}

	[Fact]
	public void RoundTripsWhatTheMenuWrites()
	{
		var config = new Config();
		var cpu = config.For("cpu");
		cpu.Color = "#1C5CA8";
		cpu.Label = "Процессор";
		cpu.Warn = 60;
		cpu.Crit = 80;
		cpu.Alerts = false;
		config.Ups.Host = "192.0.2.10";
		config.Net.NotPhysical = new List<string> { "vEthernet" };
		Assert.True(config.Save(out var error), error);

		// Written as itself, not as Пр…: the caption is the one setting the user chose,
		// in a file they are invited to read.
		Assert.Contains("\"Процессор\"", File.ReadAllText(Config.Path));

		var read = Config.Load();
		Assert.Null(read.LoadError);
		Assert.Equal("#1C5CA8", read.Get("cpu").Color);
		Assert.Equal("Процессор", read.Get("cpu").Label);
		Assert.Equal(60, read.Get("cpu").Warn);
		Assert.False(read.Get("cpu").Alerts);
		Assert.Equal("192.0.2.10", read.Ups.Host);
		Assert.Equal(new[] { "vEthernet" }, read.Net.Filters);
	}

	/// <summary>An entry holding nothing but defaults is dropped, so the file stays readable.</summary>
	[Fact]
	public void TidyDropsAnEntryThatSaysNothing()
	{
		var config = new Config();
		config.For("ram").Color = "#408080";
		config.Tidy("ram");
		Assert.NotNull(config.Get("ram").Color);

		config.For("gpu.0");
		config.Tidy("gpu.0");
		Assert.Same(config.Get("gpu.0"), config.Get("never.seen"));   // both are the shared default
	}

	/// <summary>Switching the highlight off must not be forgotten by Tidy.</summary>
	[Fact]
	public void TidyKeepsAnEntryThatOnlyTurnsAlertsOff()
	{
		var config = new Config();
		config.For("cpu").Alerts = false;
		config.Tidy("cpu");
		Assert.False(config.Get("cpu").Alerts);
	}

	[Fact]
	public void ReadsAHandEditedFileThatIsNotPerfectJson()
	{
		// A lower-case key, a // comment and a trailing comma: three things a person writes and
		// three things the strict reader threw the whole file out for.
		File.WriteAllText(Config.Path, """
			{
			  // мои пороги
			  "icons": {
			    "cpu": { "enabled": true, "warn": 60, "crit": 80, },
			  },
			}
			""");
		var config = Config.Load();
		Assert.Null(config.LoadError);
		Assert.Equal(60, config.Get("cpu").Warn);
		Assert.Equal(80, config.Get("cpu").Crit);
	}

	[Fact]
	public void BrokenJsonIsKeptAsideAndReported()
	{
		File.WriteAllText(Config.Path, "{ this is not json at all");
		var config = Config.Load();
		Assert.NotNull(config.LoadError);
		Assert.True(File.Exists(Config.Path + ".bad"));
	}

	[Fact]
	public void AnExplicitNullSectionDoesNotTakeTheProgramDown()
	{
		File.WriteAllText(Config.Path, """{ "Icons": null, "Ups": null, "Net": null, "Log": null, "Tools": null }""");
		var config = Config.Load();
		Assert.Null(config.LoadError);
		Assert.NotNull(config.Icons);
		Assert.Equal("127.0.0.1", config.Ups.Host);
		Assert.NotEmpty(config.Net.Filters);
	}

	[Fact]
	public void AnExplicitNullIconEntryBecomesDefaults()
	{
		File.WriteAllText(Config.Path, """{ "Icons": { "cpu": null } }""");
		var config = Config.Load();
		Assert.Null(config.LoadError);
		Assert.True(config.Get("cpu").Enabled);
	}

	/// <summary>An empty pattern matches every adapter description; a null one used to throw.</summary>
	[Fact]
	public void EmptyAdapterPatternsAreDropped()
	{
		var net = new NetSettings { NotPhysical = new List<string> { "", "  ", null } };
		Assert.Equal(NetSettings.BuiltInNotPhysical, net.Filters);

		net.NotPhysical = new List<string> { "", "vEthernet" };
		Assert.Equal(new[] { "vEthernet" }, net.Filters);
	}

	[Theory]
	[InlineData(false)]
	[InlineData(true)]
	public void EmptyAdapterListsResetPreviouslyConfiguredPatterns(bool blanks)
	{
		var net = new NetSettings { NotPhysical = new() { "custom" }, Include = new() { "VPN" } };
		net.NotPhysical = null;
		net.Include = null;
		Assert.Equal(new[] { "custom" }, net.Filters);
		Assert.Equal(new[] { "VPN" }, net.Included);
		var empty = blanks ? new List<string> { "", "  ", null } : new List<string>();
		net.NotPhysical = empty;
		net.Include = empty;
		Assert.Equal(NetSettings.BuiltInNotPhysical, net.Filters);
		Assert.Empty(net.Included);
	}

	[Fact]
	public void ChangingGigabyteThresholdsImmediatelyReevaluatesTheFreshReading()
	{
		var state = new TrayState();
		TrayState.Set(state.App, "_freePool", new GuidPool("test", "free", new[] { Guid.NewGuid() }));
		state.Readings.Space = new() { ("C:", 200, 1000) };
		state.Readings.SpaceAt = Environment.TickCount64;
		TrayState.Set(state.App, "_tick", 1L);
		state.Call("ShowFreeSpace");
		var slot = state.Find("free.C:");
		Assert.Equal(Alarm.Normal, TrayState.Get(slot, "Level"));
		state.Call("SetGbThresholds", slot, (double?)300, (double?)250);
		Assert.Equal(Alarm.Critical, TrayState.Get(slot, "Level"));
		Assert.Contains("порог по остатку", (string)TrayState.Get(slot, "LastDetail"));
		Assert.Equal(250d, Config.Read().Get("free.C:").CritGb);
		state.Call("SetGbThresholds", slot, null, null);
		Assert.Equal(Alarm.Normal, TrayState.Get(slot, "Level"));
		Assert.DoesNotContain("порог по остатку", (string)TrayState.Get(slot, "LastDetail"));
		Assert.Equal(200d, TrayState.Get(slot, "LastValue"));
	}

	[Fact]
	public void PollIntervalOnlyMovesUpwards()
	{
		var config = new Config { TickMs = 500 };
		Assert.Equal(2000, config.TickMs);
		config.TickMs = 10000;
		Assert.Equal(10000, config.TickMs);
		config.TickMs = 999999;
		Assert.Equal(10000, config.TickMs);
	}

	[Fact]
	public void LogIntervalHasAFloorNotACeiling()
	{
		var log = new LogSettings { EverySeconds = 5 };
		Assert.Equal(60, log.EverySeconds);   // refused, default kept
		log.EverySeconds = 3600;
		Assert.Equal(3600, log.EverySeconds);
	}

	[Fact]
	public void UpsSettingsKeepDefaultsAgainstBlanks()
	{
		var ups = new UpsSettings { Host = "  ", Community = "", Port = 0, TimeoutMs = 1 };
		Assert.Equal("127.0.0.1", ups.Host);
		Assert.Equal("public", ups.Community);
		Assert.Equal(161, ups.Port);
		Assert.Equal(1500, ups.TimeoutMs);
	}

	[Fact]
	public void SaveLeavesNoTemporaryFileBehind()
	{
		Assert.True(new Config().Save(out _));
		Assert.Empty(TempFiles());
	}

	[Fact]
	public void SaveReplacesAndRecreatesTheCompleteSettingsFile()
	{
		var config = new Config();
		Assert.True(config.Save(out var error), error);
		config.For("cpu").Label = "Процессор";
		Assert.True(config.Save(out error), error);
		Assert.Equal("Процессор", Config.Read().Get("cpu").Label);

		File.Delete(Config.Path);
		config.For("cpu").Label = "Новый процессор";
		Assert.True(config.Save(out error), error);
		Assert.Equal("Новый процессор", Config.Read().Get("cpu").Label);
		Assert.Empty(TempFiles());
	}

	[Fact]
	public void AFailedSavePreservesTheLockedSettingsFile()
	{
		var config = new Config();
		Assert.True(config.Save(out var error), error);
		var before = File.ReadAllBytes(Config.Path);
		using (var locked = new FileStream(Config.Path, FileMode.Open, FileAccess.Read, FileShare.Read))
		{
			config.For("cpu").Label = "Процессор";
			Assert.False(config.Save(out error));
			Assert.NotEmpty(error);
		}
		Assert.Equal(before, File.ReadAllBytes(Config.Path));
		Assert.Empty(TempFiles());
	}

	/// <summary>
	/// A pair with the red threshold below the yellow one used to load happily: the plate could
	/// turn red while Score() refused to rank it at all, so the summary icon left it out.
	/// </summary>
	[Fact]
	public void AnInvertedThresholdPairIsDropped()
	{
		File.WriteAllText(Config.Path, """{ "Icons": { "cpu": { "Color": "#112233", "Warn": 90, "Crit": 70 } } }""");
		var config = Config.Load();
		// A note, not an error: the file *was* read, and saying otherwise made the startup dialog
		// announce that every colour and threshold had been lost — and made a reload refuse to
		// apply a file whose only sin was one impossible pair.
		Assert.Null(config.LoadError);
		Assert.NotNull(config.LoadNote);
		Assert.Null(config.Get("cpu").Warn);
		Assert.Null(config.Get("cpu").Crit);
		Assert.Equal("#112233", config.Get("cpu").Color);
	}

	/// <summary>
	/// The regression that hit a live machine: before <c>Alerts</c> existed, switching the
	/// highlight off was written as <c>Warn = Crit = 1e9</c>, and files from those versions still
	/// carry it. Treating it as a broken value dropped it — which switched the highlight back *on*
	/// for four icons somebody had deliberately silenced, and threw the setting out of their file.
	/// </summary>
	[Fact]
	public void TheOldWayOfSwitchingTheHighlightOffIsMigratedNotDropped()
	{
		File.WriteAllText(Config.Path, """
			{ "Icons": {
			    "cpu":  { "Enabled": true, "Color": "#8000FF", "Warn": 1000000000, "Crit": 1000000000 },
			    "gpu.0": { "Enabled": true, "Warn": 1e9, "Crit": 1e9 } } }
			""");
		var config = Config.Load();

		Assert.Null(config.LoadError);
		Assert.Null(config.LoadNote);          // nothing to complain about — it was an instruction
		foreach (var id in new[] { "cpu", "gpu.0" })
		{
			Assert.False(config.Get(id).Alerts);   // the same meaning, in the current spelling
			Assert.Null(config.Get(id).Warn);
			Assert.Null(config.Get(id).Crit);
		}
		Assert.Equal("#8000FF", config.Get("cpu").Color);
		// And the file is rewritten in the new spelling when it is next saved.
		Assert.True(config.TakeDirty());
	}

	/// <summary>An explicit Alerts already in the file wins: migration must not overwrite it.</summary>
	[Fact]
	public void MigrationDoesNotOverrideAnExplicitAlertsFlag()
	{
		File.WriteAllText(Config.Path,
			"""{ "Icons": { "cpu": { "Alerts": true, "Warn": 1000000000, "Crit": 1000000000 } } }""");
		var config = Config.Load();
		Assert.True(config.Get("cpu").Alerts);
		Assert.Null(config.Get("cpu").Warn);
	}

	/// <summary>
	/// NaN and Infinity, as a literal or as a string, never reach the validation: the strict JSON
	/// reader refuses the whole file. This used to be checked only by the threshold coming out
	/// empty — which is just as true of a file that was not read at all — and the README promised
	/// a note for both.
	/// </summary>
	[Theory]
	[InlineData("""{ "Icons": { "cpu": { "Warn": NaN } } }""")]
	[InlineData("""{ "Icons": { "cpu": { "Crit": "Infinity" } } }""")]
	public void NaNAndInfinityMakeTheFileUnreadable(string json)
	{
		File.WriteAllText(Config.Path, json);
		var config = Config.Load();
		Assert.NotNull(config.LoadError);
		Assert.True(File.Exists(Config.Path + ".bad"));
	}

	/// <summary>
	/// What the validation does catch, with a note and the rest of the file applied: a finite number
	/// out of range, and an overflowing one, which the reader turns into an infinity.
	/// </summary>
	[Theory]
	[InlineData("2e6")]
	[InlineData("1e400")]
	public void AnOutOfRangeThresholdIsDroppedWithANote(string warn)
	{
		File.WriteAllText(Config.Path, $$"""{ "Icons": { "cpu": { "Color": "#112233", "Warn": {{warn}} } } }""");
		var config = Config.Load();
		Assert.Null(config.LoadError);
		Assert.NotNull(config.LoadNote);
		Assert.Null(config.Get("cpu").Warn);
		Assert.Equal("#112233", config.Get("cpu").Color);
	}

	/// <summary>The dialog parses with double.TryParse, which does accept NaN and Infinity.</summary>
	[Fact]
	public void SaneRefusesWhatTheDialogCanParse()
	{
		Assert.False(Config.Sane(double.NaN));
		Assert.False(Config.Sane(double.PositiveInfinity));
		Assert.True(Config.Sane(null));
		Assert.True(Config.Sane(70));
	}

	/// <summary>
	/// The P1 this exists for: a file that failed to load and stayed where it was carries its own
	/// write time, so it did not count as changed — and the scheduled save wrote the defaults over
	/// the only copy of the settings.
	/// </summary>
	[Fact]
	public void ABrokenFileLeftInPlaceMustBeReadBeforeAnythingIsWrittenOverIt()
	{
		File.WriteAllText(Config.Path + ".bad", "an earlier backup");
		File.WriteAllText(Config.Path, "{ broken, and the backup slot is taken");
		var config = Config.Load();
		Assert.NotNull(config.LoadError);
		Assert.True(File.Exists(Config.Path));      // left in place: .bad was already there
		Assert.False(config.ChangedOnDisk);         // which is why this alone was not enough
		Assert.True(config.MustReadBeforeWrite);
	}

	/// <summary>Moved aside to .bad, there is nothing left to write over.</summary>
	[Fact]
	public void ABrokenFileMovedAsideNeedsNoReadBeforeWriting()
	{
		File.WriteAllText(Config.Path, "{ broken");
		var config = Config.Load();
		Assert.NotNull(config.LoadError);
		Assert.False(File.Exists(Config.Path));
		Assert.False(config.MustReadBeforeWrite);
	}

	/// <summary>
	/// A lone threshold judged against the built-in one it is paired with. <c>"Crit": 50</c> on a
	/// RAID disk, whose built-in yellow is 55, passed the file validation and switched the alarm off
	/// for good — a disk failing its SMART verdict included.
	/// </summary>
	[Fact]
	public void ALoneThresholdUpsideDownAgainstTheBuiltInOneIsDroppedWithANote()
	{
		var config = new Config();
		config.For("disk.raid.WD-1").Crit = 50;
		Assert.False(config.KeepInOrder("disk.raid.WD-1", 55, 65));
		Assert.Null(config.Get("disk.raid.WD-1").Crit);
		Assert.NotNull(config.LoadNote);

		config.For("cpu").Crit = 80;
		Assert.True(config.KeepInOrder("cpu", 70, 85));
		Assert.Equal(80, config.Get("cpu").Crit);

		// A metric that never alarms on its own: a lone red threshold there can never be reached.
		config.For("vol.C:").Crit = 100;
		Assert.False(config.KeepInOrder("vol.C:", Alarm.Never, Alarm.Never));
	}

	/// <summary>
	/// After a start on defaults, a restored file's slot table wins: the one in memory was built in
	/// the order the sources answered, with no history behind it.
	/// </summary>
	[Fact]
	public void SlotsFromAStartOnDefaultsOnlyAddWhatTheFileDoesNotContradict()
	{
		var g1 = "6f2a1c40-9d3b-4f7e-a1c2-7c9e5b000051";
		var g2 = "6f2a1c40-9d3b-4f7e-a1c2-7c9e5b000052";
		var g3 = "6f2a1c40-9d3b-4f7e-a1c2-7c9e5b000053";
		var file = new Config();
		file.Slots["net"] = new Dictionary<string, string> { ["A"] = g2, ["B"] = g1 };
		var memory = new Dictionary<string, Dictionary<string, string>>
		{
			["net"] = new() { ["A"] = g1, ["C"] = g3, ["D"] = g2 },
			["vol"] = new() { ["C:"] = g1 },
		};
		file.AddSlotsFrom(memory);
		Assert.Equal(g2, file.Slots["net"]["A"]);          // the file's history wins
		Assert.Equal(g3, file.Slots["net"]["C"]);          // a newcomer nobody contradicts is kept
		Assert.False(file.Slots["net"].ContainsKey("D"));  // its GUID belongs to A in the file
		Assert.Equal(g1, file.Slots["vol"]["C:"]);
		Assert.True(file.TakeDirty());
	}

	/// <summary>Gigabytes left: the red threshold is the lower number, so the check is reversed.</summary>
	[Fact]
	public void GigabyteThresholdsAreValidatedTheOtherWayRound()
	{
		File.WriteAllText(Config.Path, """{ "Icons": { "free.C:": { "WarnGb": 5, "CritGb": 50 } } }""");
		var config = Config.Load();
		Assert.Null(config.LoadError);
		Assert.NotNull(config.LoadNote);
		Assert.Null(config.Get("free.C:").WarnGb);

		File.WriteAllText(Config.Path, """{ "Icons": { "free.C:": { "WarnGb": 50, "CritGb": 5 } } }""");
		config = Config.Load();
		Assert.Null(config.LoadError);
		Assert.Null(config.LoadNote);
		Assert.Equal(50, config.Get("free.C:").WarnGb);
		Assert.Equal(5, config.Get("free.C:").CritGb);
	}

	/// <summary>
	/// Read() is what the watcher and "Перечитать настройки" use. It must not move the file aside:
	/// an editor saves in more than one step, and an intermediate state used to cost the user their
	/// file name and the previous backup with it.
	/// </summary>
	[Fact]
	public void ReadDoesNotTouchABrokenFile()
	{
		File.WriteAllText(Config.Path, "{ half a file");
		var config = Config.Read();
		Assert.NotNull(config.LoadError);
		Assert.True(File.Exists(Config.Path));
		Assert.False(File.Exists(Config.Path + ".bad"));
	}

	/// <summary>The previous backup is not overwritten: two bad saves in a row used to leave only
	/// the second broken file and nothing else.</summary>
	[Fact]
	public void AnExistingBackupIsKept()
	{
		File.WriteAllText(Config.Path + ".bad", "the good old settings");
		File.WriteAllText(Config.Path, "{ broken again");
		var config = Config.Load();
		Assert.NotNull(config.LoadError);
		Assert.Equal("the good old settings", File.ReadAllText(Config.Path + ".bad"));
	}

	/// <summary>Which tray identity each source holds has to survive a restart.</summary>
	[Fact]
	public void SlotAssignmentsRoundTrip()
	{
		var config = new Config();
		var store = (IGuidStore)config;
		var guid = new Guid("6f2a1c40-9d3b-4f7e-a1c2-7c9e5b000051");
		store.Set("net", "Intel 2.5GbE", guid);
		Assert.True(config.TakeDirty());
		Assert.False(config.TakeDirty());
		Assert.True(config.Save(out var error), error);

		var read = (IGuidStore)Config.Load();
		Assert.True(read.TryGet("net", "Intel 2.5GbE", out var back));
		Assert.Equal(guid, back);
		Assert.Equal("Intel 2.5GbE", read.OwnerOf("net", guid));
	}

	/// <summary>Renaming an id carries the settings over — two ids had to change to become stable.</summary>
	[Fact]
	public void RenameMovesTheEntry()
	{
		var config = new Config();
		config.For("gpu.0").Color = "#112233";
		Assert.False(config.TakeDirty());
		Assert.True(config.Rename("gpu.0", "gpu.a1b2c3d4"));
		Assert.True(config.TakeDirty());
		Assert.Equal("#112233", config.Get("gpu.a1b2c3d4").Color);
		Assert.Null(config.Get("gpu.0").Color);
		// Nothing to move, and never over an entry that already exists.
		config.For("gpu.1").Color = "#445566";
		Assert.False(config.Rename("gpu.1", "gpu.a1b2c3d4"));
		Assert.False(config.Rename("gpu.0", "gpu.a1b2c3d4"));
		Assert.False(config.TakeDirty());
	}

	[Fact]
	public void TidyKeepsTheNewPerIconSettings()
	{
		var config = new Config();
		config.For("fan.Nuvoton/Fan #2").Stall = "zero-ok";
		config.Tidy("fan.Nuvoton/Fan #2");
		Assert.Equal("zero-ok", config.Get("fan.Nuvoton/Fan #2").Stall);

		config.For("ups").Required = true;
		config.Tidy("ups");
		Assert.True(config.Get("ups").Required);
	}

	[Fact]
	public void SensorProfileAndLogLimitAreReadBack()
	{
		File.WriteAllText(Config.Path, """
			{ "Sensors": { "UseSensorDriver": false },
			  "Log": { "Enabled": true, "MaxMb": 4 },
			  "Net": { "Include": ["vEthernet (LAN)"], "Bandwidth": { "Wi-Fi": 1200 } } }
			""");
		var config = Config.Load();
		Assert.Null(config.LoadError);
		Assert.False(config.Sensors.UseSensorDriver);
		Assert.Equal(4, config.Log.MaxMb);
		Assert.Equal(new[] { "vEthernet (LAN)" }, config.Net.Included);
		Assert.Equal(1200, config.Net.BandwidthFor("Intel Wi-Fi 6E AX211"));
		Assert.Null(config.Net.BandwidthFor("Realtek 2.5GbE"));
	}

	/// <summary>Of two matching substrings the longer one is meant, whichever comes first.</summary>
	[Theory]
	[InlineData("""{ "Ethernet": 100, "Ethernet 3": 1000 }""")]
	[InlineData("""{ "Ethernet 3": 1000, "Ethernet": 100 }""")]
	public void TheLongestBandwidthPatternWins(string bandwidth)
	{
		File.WriteAllText(Config.Path, $$"""{ "Net": { "Bandwidth": {{bandwidth}} } }""");
		var config = Config.Load();
		Assert.Equal(1000, config.Net.BandwidthFor("Ethernet 3"));
		Assert.Equal(100, config.Net.BandwidthFor("Ethernet 2"));
	}

	/// <summary>
	/// The scan setting goes onto the command line of a process started with an administrator token,
	/// after a path vetted only for where it lives. Anything but a scan is dropped, with a note.
	/// </summary>
	[Theory]
	[InlineData("--scan-open -d csmi /c calc")]
	[InlineData("--scan-open -d csmi --drivedb=C:\\Users\\Public\\x.h")]
	[InlineData("-d csmi")]
	[InlineData("--scan -d \"csmi\"")]
	[InlineData("--scan -d -x")]
	public void ASmartctlScanThatIsNotAScanIsDropped(string scan)
	{
		File.WriteAllText(Config.Path, System.Text.Json.JsonSerializer.Serialize(new { Tools = new { SmartctlScan = scan } }));
		var config = Config.Load();
		Assert.Null(config.LoadError);
		Assert.Contains("Tools.SmartctlScan", config.LoadNote);
		Assert.Equal("--scan-open -d csmi", config.Tools.SmartctlScan);
		Assert.True(config.TakeDirty());
		Assert.False(config.TakeDirty());
		Assert.True(config.Save(out var error), error);
		var saved = Config.Read();
		Assert.Null(saved.LoadNote);
		Assert.Equal(ToolSettings.DefaultScan, saved.Tools.SmartctlScan);
		Assert.False(saved.TakeDirty());
	}

	[Theory]
	[InlineData("--scan-open -d csmi")]
	[InlineData("--scan-open -d megaraid,0")]
	[InlineData("--scan -d aacraid,0,0,1")]
	[InlineData("--scan-open --device=sat+megaraid,2")]
	[InlineData("--scan-open -d areca,1/2")]
	public void ARealScanIsKept(string scan)
	{
		File.WriteAllText(Config.Path, System.Text.Json.JsonSerializer.Serialize(new { Tools = new { SmartctlScan = scan } }));
		var config = Config.Load();
		Assert.Null(config.LoadNote);
		Assert.Equal(scan, config.Tools.SmartctlScan);
	}

	[Fact]
	public void SavePreservesAnExternalEditEvenBetweenComparisonAndReplace()
	{
		File.WriteAllText(Config.Path, """{"Icons":{"cpu":{"Label":"original"}}}""");
		var local = Config.Read();
		local.For("cpu").Color = "#123456";
		local.BeforeReplace = () => File.WriteAllText(Config.Path, """{"Icons":{"cpu":{"Label":"external"}}}""");
		Assert.False(local.Save(out _, out var changed));
		Assert.True(changed);
		Assert.Equal("external", Config.Read().Get("cpu").Label);
		Assert.Null(Config.Read().Get("cpu").Color);
	}

	[Fact]
	public void InvalidBandwidthAndGigabyteLimitsNeverReachSerialization()
	{
		File.WriteAllText(Config.Path, """
			{"Net":{"Bandwidth":{"LAN":1e400,"Wi-Fi":123}},"Icons":{"free.C:":{"Warn":1e9,"Crit":1e9,"WarnGb":1e400}}}
			""");
		var config = Config.Read();
		Assert.Contains("Net.Bandwidth.LAN", config.LoadNote);
		Assert.Null(config.Net.BandwidthFor("LAN"));
		Assert.Equal(123, config.Net.BandwidthFor("Wi-Fi"));
		Assert.False(config.Get("free.C:").Alerts);
		Assert.Null(config.Get("free.C:").WarnGb);
		Assert.True(config.Save(out var error), error);
	}


	private static void CheckFields(System.Text.Json.JsonElement value, System.Text.Json.JsonElement schema,
		System.Text.Json.JsonElement root, string path)
	{
		if (schema.TryGetProperty("$ref", out var reference))
			schema = root.GetProperty("$defs").GetProperty(reference.GetString().Split('/').Last());
		if (value.ValueKind == System.Text.Json.JsonValueKind.Array)
		{
			foreach (var item in value.EnumerateArray()) CheckFields(item, schema.GetProperty("items"), root, path);
		}
		if (value.ValueKind != System.Text.Json.JsonValueKind.Object) return;
		foreach (var field in value.EnumerateObject())
		{
			var key = path + "." + field.Name;
			if (schema.TryGetProperty("properties", out var known) && known.TryGetProperty(field.Name, out var rule))
				CheckFields(field.Value, rule, root, key);
			else
			{
				Assert.True(schema.TryGetProperty("additionalProperties", out var extra) &&
					extra.ValueKind == System.Text.Json.JsonValueKind.Object, $"Unknown schema field {key}");
				CheckFields(field.Value, extra, root, key);
			}
		}
	}

	[Theory]
	[InlineData("guide.md")]
	[InlineData("guide.ru.md")]
	public void DocumentedConfigExamplesUseTheShippedSchemaAndLoad(string name)
	{
		var schemaFile = Path.Combine(AppContext.BaseDirectory, "TrayMon.schema.json");
		using var schema = System.Text.Json.JsonDocument.Parse(File.ReadAllText(schemaFile));
		var properties = schema.RootElement.GetProperty("properties");
		var source = File.ReadAllText(Path.Combine(AppContext.BaseDirectory, name));
		var examples = System.Text.RegularExpressions.Regex.Matches(source, "(?ms)^```json\r?\n(.*?)^```");
		Assert.NotEmpty(examples);
		foreach (System.Text.RegularExpressions.Match example in examples)
		{
			var json = example.Groups[1].Value;
			using var document = System.Text.Json.JsonDocument.Parse(json);
			CheckFields(document.RootElement, schema.RootElement, schema.RootElement, name);
			File.WriteAllText(Config.Path, json);
			var config = Config.Read();
			Assert.Null(config.LoadError);
			Assert.Null(config.LoadNote);
		}
		Assert.Equal(2000, properties.GetProperty("TickMs").GetProperty("minimum").GetInt32());
		Assert.Equal(60000, properties.GetProperty("TickMs").GetProperty("maximum").GetInt32());
		Assert.Equal(30, properties.GetProperty("Log").GetProperty("properties")
			.GetProperty("EverySeconds").GetProperty("minimum").GetInt32());
	}


	[Fact]
	public void SettingsSaveKeepsTheLocalSchemaReference()
	{
		File.WriteAllText(Config.Path, """{"$schema":"./TrayMon.schema.json","Icons":{"cpu":{"Enabled":true}}}""");
		var config = Config.Read();
		config.For("cpu").Color = "#123456";
		Assert.True(config.Save(out var error), error);
		Assert.Equal("./TrayMon.schema.json", Config.Read().SchemaReference);
	}

}
