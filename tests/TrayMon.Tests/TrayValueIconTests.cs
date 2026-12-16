using System.Drawing;
using System.Reflection;
using TrayMon;
using Xunit;

namespace TrayMon.Tests;

// Keep tests that use the shared UI rendering caches in this class so xUnit runs them sequentially.
public sealed class TrayValueIconTests
{
	[Theory]
	[InlineData(214, 170, 0)]
	[InlineData(196, 48, 32)]
	[InlineData(70, 70, 70)]
	[InlineData(255, 0, 255)]
	[InlineData(255, 0, 0)]
	public void AutoInkChoosesTheStrongerContrast(int red, int green, int blue)
	{
		var plate = Color.FromArgb(red, green, blue);
		var ink = TrayValueIcon.AutoInk(plate);
		var contrast = TrayValueIcon.Contrast(plate, ink);
		Assert.True(contrast >= 4.5);
		Assert.True(contrast >= TrayValueIcon.Contrast(plate, ink == Color.Black ? Color.White : Color.Black));
	}

	[Fact]
	public void EveryBuiltInPlateHasReadableAutomaticDigits()
	{
		var colors = typeof(TrayApp).GetFields(BindingFlags.Static | BindingFlags.NonPublic)
			.Where(field => field.FieldType == typeof(Color)).Select(field => (Color)field.GetValue(null));
		foreach (var color in colors)
			Assert.True(TrayValueIcon.Contrast(color, TrayValueIcon.AutoInk(color)) >= 4.5, color.ToString());
	}

	[Fact]
	public void DeadPreviewUsesTheSameDashForAllSizesAndInks()
	{
		foreach (var side in new[] { 16, 24, 32 })
		foreach (var ink in new Color?[] { null, Color.Black, Color.White })
		{
			using var preview = new Bitmap(side, side);
			using var actual = new Bitmap(side, side);
			using (var g = Graphics.FromImage(preview))
				TrayValueIcon.PaintIcon(g, side, "85", TrayValueIcon.DeadPlate, ink, Alarm.Dead);
			using (var g = Graphics.FromImage(actual))
				TrayValueIcon.PaintIcon(g, side, "—", TrayValueIcon.DeadPlate, ink, Alarm.Dead);
			for (var x = 0; x < side; x++)
			for (var y = 0; y < side; y++)
				Assert.Equal(actual.GetPixel(x, y), preview.GetPixel(x, y));
		}
	}
}
