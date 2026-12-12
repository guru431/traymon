using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace TrayMon;

/// <summary>
/// Writes the handful of events that mean hardware is failing — a RAID disk failing its SMART
/// verdict, a fan that has stopped, the UPS on battery, a volume out of space — into the Windows
/// Application log.
///
/// This is the one thing here that reaches beyond the machine's own screen. A tray icon needs
/// somebody looking at it; a server does not have one. Every monitoring system already installed
/// on such a machine reads the event log, so one line there costs nothing and is picked up by
/// tooling that exists, instead of asking anyone to add a process.
///
/// Written through ReportEvent rather than System.Diagnostics.EventLog: that class is a separate
/// NuGet package on .NET, and the README promises one executable plus a few DLLs. The source is
/// registered on first use — the program runs elevated, so it can — pointing at the same generic
/// message file eventcreate.exe uses, which is what makes the text render instead of appearing
/// as "the description for event ID cannot be found".
///
/// Transitions happen once in months. Nothing here runs on a tick.
///
/// So does the start and the stop of the program itself, as Information. Silence in the log reads
/// the same whether everything is fine or TrayMon is not running at all — a crash takes the icons
/// away without a trace, and the logon task starts nothing after an unattended reboot — so a
/// monitoring system can only tell the two apart by "no start event after the boot". The start
/// event also tries the channel at once, instead of after the first alarm that failed to arrive.
/// </summary>
internal static class WindowsLog
{
	private const string Source = "TrayMon";
	private const ushort EventTypeWarning = 2, EventTypeError = 1, EventTypeInformation = 4;

	/// <summary>Event id 1000, the generic "information" string in EventCreate's message table.</summary>
	private const uint GenericEventId = 1000;

	[DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
	private static extern IntPtr RegisterEventSourceW(string server, string source);

	[DllImport("advapi32.dll", SetLastError = true)]
	[return: MarshalAs(UnmanagedType.Bool)]
	private static extern bool DeregisterEventSource(IntPtr handle);

	[DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
	[return: MarshalAs(UnmanagedType.Bool)]
	private static extern bool ReportEventW(IntPtr handle, ushort type, ushort category, uint eventId,
											IntPtr userSid, ushort stringCount, uint dataSize,
											string[] strings, IntPtr rawData);

	private static bool _registered;
	private static readonly object SourceGate = new();
	private static string _registrationError;
	private static string _writeError;

	/// <summary>Why the last write did not happen; shown in the diagnostics window.</summary>
	public static string LastError => string.Join(" · ", new[] { _registrationError, _writeError }.OfType<string>()) is { Length: > 0 } errors ? errors : null;

	public static void Write(string message, bool critical) =>
		Write(message, critical ? EventTypeError : EventTypeWarning);

	/// <summary>An event that is not a problem: the program starting or stopping.</summary>
	public static void Note(string message) => Write(message, EventTypeInformation);

	private static void Write(string message, ushort type)
	{
		var handle = IntPtr.Zero;
		try
		{
			Register();
			handle = RegisterEventSourceW(null, Source);
			if (handle == IntPtr.Zero)
			{
				_writeError = "журнал Windows: источник не открылся (код " +
							Marshal.GetLastWin32Error().ToString(System.Globalization.CultureInfo.InvariantCulture) + ")";
				return;
			}
			if (!ReportEventW(handle, type, 0, GenericEventId,
							  IntPtr.Zero, 1, 0, new[] { message }, IntPtr.Zero))
				_writeError = "журнал Windows: запись не принята (код " +
							Marshal.GetLastWin32Error().ToString(System.Globalization.CultureInfo.InvariantCulture) + ")";
			else
				_writeError = null;
		}
		catch (Exception ex)
		{
			// A monitor that cannot write a log line is still a monitor.
			_writeError = "журнал Windows: " + ex.Message;
		}
		finally
		{
			if (handle != IntPtr.Zero) DeregisterEventSource(handle);
		}
	}

	/// <summary>
	/// Creates or repairs the source key. Registration failures stay visible and are retried
	/// separately from event delivery.
	/// </summary>
private static void Register()
	{
		lock (SourceGate)
		{
			if (_registered) return;
			try
			{
				const string path = @"SYSTEM\CurrentControlSet\Services\EventLog\Application\" + Source;
				using (var existing = Registry.LocalMachine.OpenSubKey(path))
				{
					if (existing?.GetValue("EventMessageFile") is string { Length: > 0 } &&
						existing.GetValue("TypesSupported") is int supported && (supported & 7) == 7)
					{
						_registered = true;
						_registrationError = null;
						return;
					}
				}
				using var key = Registry.LocalMachine.CreateSubKey(path) ?? throw new IOException("раздел источника недоступен");
				key.SetValue("EventMessageFile", Path.Combine(Environment.SystemDirectory, "EventCreate.exe"), RegistryValueKind.ExpandString);
				key.SetValue("TypesSupported", 7, RegistryValueKind.DWord);
				_registered = true;
				_registrationError = null;
			}
			catch (Exception ex)
			{
				_registrationError = "журнал Windows: источник не зарегистрирован — " + ex.Message;
			}
		}
	}
}
