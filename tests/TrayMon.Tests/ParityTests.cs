using System.Reflection;
using System.Text.Json;
using Xunit;

namespace TrayMon.Tests;

public sealed class ParityTests
{
	internal static readonly JsonElement Cases = JsonSerializer.Deserialize<JsonElement>(
		File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "cases.json")));

	[Fact]
	public void SuffixesAndFullPools()
	{
		var icons = Cases.GetProperty("icons");
		Assert.Equal(17, icons.EnumerateObject().Count());
		foreach (var pair in icons.EnumerateObject())
		{
			var value = typeof(TrayApp).GetField(pair.Value[0].GetString(), BindingFlags.Static | BindingFlags.NonPublic).GetValue(null);
			var ids = value is Guid guid ? new[] { guid } : (Guid[])value;
			Assert.Equal(pair.Value[1].GetString().Split(' ').Select(s => Guid.Parse(Cases.GetProperty("prefix").GetString() + s)), ids);
			if (ids.Length == 1) continue;
			IGuidStore store = new Config();
			for (var i = 0; i < ids.Length; i++) store.Set(pair.Name, $"key{i}", ids[i]);
			var pool = new GuidPool(pair.Name, pair.Name, ids, store);
			Assert.Null(pool.For("absent", allowDisplace: false));
			Assert.Equal(ids[0], pool.For("key0"));
			Assert.Equal("key0", store.OwnerOf(pair.Name, ids[0]));
		}
	}

	[Fact]
	public void AlarmsAndText()
	{
		var level = Alarm.Unknown;
		foreach (var row in Cases.GetProperty("alarm").EnumerateArray())
		{
			level = Alarm.LevelOf(level, row[0].Deserialize<double?>(), 70, 85, true);
			Assert.Equal(row[1].GetInt32(), level);
		}
		foreach (var row in Cases.GetProperty("scale").EnumerateArray())
			Assert.Equal(row[1].GetDouble(), Scale.Score(row[0].GetDouble(), 70, 85));
		foreach (var row in Cases.GetProperty("format").EnumerateArray())
		{
			var value = row[1].GetDouble();
			var text = row[0].GetString() switch
			{
				"cpu" => Format.Whole(value), "fan" => Format.Rpm(value), "net" => Format.PerThousand(value),
				_ => throw new InvalidDataException()
			};
			Assert.Equal(row[2].GetString(), text);
		}
	}

	[Fact]
	public void StorageAndIdentity()
	{
		foreach (var row in Cases.GetProperty("temperatures").EnumerateArray())
		{
			var data = new byte[40];
			data[4] = 40;
			data[12] = 1;
			BitConverter.GetBytes(row[0].GetInt16()).CopyTo(data, 26);
			data[10] = row[1].GetByte();
			data[8] = row[2].GetByte();
			Assert.Equal(row[3].Deserialize<double?>(), StorageTemperature.Parse(data, data.Length));
			if (row[3].ValueKind != JsonValueKind.Null)
				Assert.Equal((row[1].GetDouble(), row[2].GetDouble()), StorageTemperature.Limits(data, data.Length));
		}
		var disks = Cases.GetProperty("disks").EnumerateArray().ToArray();
		var merged = Program.Merge(disks.Select(r => new DiskReading(r[0].GetString(), 40, null, null)
			{ Serial = r[1].GetString() }).ToList(), Cases.GetProperty("library").Deserialize<List<DiskReading>>());
		Assert.True(merged[0].Worn);
		Assert.Equal(disks.Select(r => r[2].GetString()), TrayApp.DiskKeys(merged));
	}

	[Fact]
	public void AdapterAndPowerStates()
	{
		var net = Cases.GetProperty("network").Deserialize<NetSettings>();
		foreach (var row in Cases.GetProperty("adapters").EnumerateArray())
		{
			var name = row[0].GetString();
			Assert.Equal(row[1].GetBoolean(), PerfSensors.MatchesAdapter(name, net.Included, net.Filters));
			Assert.Equal(row[2].Deserialize<double?>(), net.BandwidthFor(name));
		}
		var battery = Cases.GetProperty("battery").Deserialize<bool?[]>();
		var bypass = Cases.GetProperty("bypass").Deserialize<int[]>();
		var degraded = Cases.GetProperty("degraded").Deserialize<int[]>();
		for (var code = 1; code <= 20; code++)
		{
			var ups = new UpsReading { Status = code };
			Assert.Equal(battery[code - 1], ups.OnBattery);
			Assert.Equal(code is >= 2 and <= 17 ? bypass.Contains(code) : (bool?)null, ups.Bypass);
			Assert.Equal(degraded.Contains(code), ups.Degraded);
		}
	}
}
