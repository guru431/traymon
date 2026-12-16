namespace TrayMon;

internal static class Product
{
#if TRAYMON_R
	public const string Name = "TrayMonR";
#else
	public const string Name = "TrayMonN";
#endif
}
