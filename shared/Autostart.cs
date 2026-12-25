using System.Runtime.InteropServices;
using System.Security;
using System.Security.AccessControl;
using System.Security.Principal;
using Microsoft.Win32;

namespace TrayMon;

/// <summary>
/// Start with Windows, and a desktop shortcut for starting by hand.
///
/// Autostart is a scheduled task rather than a Startup-folder shortcut: TrayMon needs an
/// elevated token (the CPU temperature comes from an MSR driver), and a shortcut would raise
/// a UAC prompt at every logon. A task with RunLevel HighestAvailable does not.
///
/// That is also why the folder is checked first. The task is the one thing here that grants a
/// standing, prompt-free elevation to whatever sits at a path; if an ordinary process of the
/// same user can overwrite that path, the task will happily start the replacement.
///
/// The task is created through the Task Scheduler COM service rather than by handing an XML
/// file to schtasks.exe. The file was the problem: it had to be written somewhere both this
/// process and schtasks could reach, which meant %TEMP% — a folder any process of this user can
/// write to — and it was read back moments later by a process holding an elevated token. A
/// watcher on that folder had a window in which to replace the &lt;Command&gt; element and get
/// itself a HighestAvailable task, which is exactly the asset the folder check exists to
/// protect. COM takes the document as a string, so there is no file, no search for schtasks.exe
/// along the executable's own folder, an HRESULT instead of parsed stderr, and no XML to read
/// back and unescape.
/// </summary>
internal static class Autostart
{
	public const string TaskName = "TrayMon";

	// TASK_CREATION, TASK_ACTION_TYPE and the HRESULT returned for an absent task.
	private const int CreateTask = 2, UpdateTask = 4;
	private const int ExecAction = 0, HighestRunLevel = 1;
	private const int TaskNotFound = unchecked((int)0x80070002);

	/// <summary>TASK_LOGON_INTERACTIVE_TOKEN.</summary>
	private const int InteractiveToken = 3;

	/// <summary>TASK_TRIGGER_LOGON.</summary>
	private const int LogonTrigger = 9;

	/// <summary>
	/// The executable a task or a shortcut should start — null when there is no such thing.
	///
	/// <c>Environment.ProcessPath</c> is not it. Running the assembly through the runtime
	/// (through dotnet.exe, which both README versions recommend for looking at the
	/// unprivileged behaviour) makes that dotnet.exe, so the menu built a shortcut and a task for
	/// dotnet.exe without the DLL argument, checked the permissions of the runtime's folder, and
	/// looked for dotnet's path among the remembered tray positions. The apphost next to the
	/// assembly is the real answer; when it is absent the install actions have nothing to point at
	/// and say so instead of creating something broken.
	/// </summary>
	public static string ExePath { get; } = ResolveExecutable();

	private static string ResolveExecutable()
	{
		var running = Environment.ProcessPath;
		var assemblyName = typeof(Autostart).Assembly.GetName().Name;
		var appName = assemblyName == "TrayMonR.Provider" ? Product.Name : assemblyName;
		var apphost = Path.Combine(AppContext.BaseDirectory, appName + ".exe");
		var host = Path.GetFileNameWithoutExtension(running);
		if (!string.IsNullOrEmpty(running) &&
			!string.Equals(host, "dotnet", StringComparison.OrdinalIgnoreCase) &&
			!string.Equals(host, "TrayMonR.Provider", StringComparison.OrdinalIgnoreCase))
			return Path.ChangeExtension(running, ".exe");
		return File.Exists(apphost) ? apphost : null;
	}

	/// <summary>False when the program was started through the runtime and there is no apphost to
	/// register — the menu then explains that instead of installing dotnet.exe.</summary>
	public static bool Installable => ExePath is not null;

	private const string NoApphost =
		"Рядом со сборкой нет " + Product.Name + ".exe. Для автозапуска и ярлыка нужен исполняемый файл программы.";

	private static dynamic Service()
	{
		var type = Type.GetTypeFromProgID("Schedule.Service");
		if (type is null) return null;
		dynamic service = Activator.CreateInstance(type);
		service.Connect();
		return service;
	}

	/// <summary>What the scheduler holds under our name.</summary>
	public enum TaskState
	{
		/// <summary>No such task.</summary>
		None,

		/// <summary>The scheduler could not be reached, so nothing is known.</summary>
		Unreadable,

		/// <summary>Starts this executable, for this account, enabled, with a logon trigger.</summary>
		Ours,

		/// <summary>Exists and starts something else, or belongs to another account.</summary>
		Foreign,

		/// <summary>Ours, but switched off or missing the trigger that would ever start it.</summary>
		Disabled,

		/// <summary>Exists and carries no action at all — it can never start anything.</summary>
		Broken,
	}

	/// <summary>
	/// Reads the task back properly.
	///
	/// This used to compare the path of the first action and nothing else, and treated "no action
	/// at all" as a match, so the menu showed autostart as enabled for a task that was switched
	/// off, had lost its logon trigger, belonged to another account or carried nothing to run.
	/// </summary>
	public static TaskState State(out string command, out string note) =>
		StateFor(ExePath, null, out command, out note);

	internal static TaskState StateFor(string executable, string legacyExecutable, out string command, out string note)
	{
		command = null;
		note = null;
		try
		{
			dynamic service = Service();
			if (service is null) { note = "планировщик заданий недоступен (Schedule.Service)"; return TaskState.Unreadable; }
			dynamic folder = service.GetFolder("\\");
			dynamic task;
			try { task = folder.GetTask(TaskName); }
			catch (Exception ex) when (ex.HResult == TaskNotFound) { return TaskState.None; }

			var state = InspectTask((object)task, executable, IsCurrentUser, out command, out note);
			return state == TaskState.Foreign && legacyExecutable is not null && Same(command, legacyExecutable)
				? InspectTask((object)task, legacyExecutable, IsCurrentUser, out command, out note)
				: state;
		}
		catch (Exception ex)
		{
			note = ex.Message;
			return TaskState.Unreadable;
		}
	}

	internal static TaskState InspectTask(object registeredTask, string executable, Func<string, bool> isCurrentUser,
										 out string command, out string note)
	{
		command = note = null;
		try
		{
			dynamic task = registeredTask;
			dynamic definition = task.Definition;
dynamic actions = definition.Actions;
			if ((int)actions.Count != 1 || (int)actions[1].Type != ExecAction)
			{
				note = "ожидалось одно действие запуска программы";
				return TaskState.Broken;
			}
			string path = actions[1].Path;
			command = path?.Trim().Trim('"');
			if (string.IsNullOrWhiteSpace(command) || executable is null)
			{
				note = "не удалось установить принадлежность задачи";
				return TaskState.Broken;
			}
			if (!string.Equals(command, executable, StringComparison.OrdinalIgnoreCase))
			{
				note = "задача запускает другой файл";
				return TaskState.Foreign;
			}

			string user = definition.Principal.UserId;
			if (string.IsNullOrWhiteSpace(user))
			{
				note = "в задаче не указана учётная запись";
				return TaskState.Broken;
			}
			if (!isCurrentUser(user))
			{
				note = "задача принадлежит другой учётной записи";
				return TaskState.Foreign;
			}

			string arguments = actions[1].Arguments;
			if (!string.IsNullOrWhiteSpace(arguments))
			{
				note = "действие содержит аргументы запуска";
				return TaskState.Broken;
			}

			if ((int)definition.Principal.LogonType != InteractiveToken ||
				(int)definition.Principal.RunLevel != HighestRunLevel)
			{
				note = "ожидался интерактивный запуск с повышением";
				return TaskState.Broken;
			}

			dynamic triggers = definition.Triggers;
			var triggersCount = (int)triggers.Count;
			if (triggersCount > 1 || (triggersCount == 1 && (int)triggers[1].Type != LogonTrigger))
			{
				note = "ожидался один триггер входа";
				return TaskState.Broken;
			}
			if (triggersCount == 1)
			{
				string triggerUser = triggers[1].UserId;
				if (string.IsNullOrWhiteSpace(triggerUser) || !isCurrentUser(triggerUser))
				{
					note = "триггер входа настроен для другой учётной записи";
					return TaskState.Broken;
				}
			}
			if (!(bool)task.Enabled || triggersCount == 0 || !(bool)triggers[1].Enabled)
			{
				note = "задача или её триггер входа отключены";
				return TaskState.Disabled;
			}
			return TaskState.Ours;
		}
		catch (Exception ex)
		{
			note = ex.Message;
			return TaskState.Unreadable;
		}
	}

	internal static bool CanDelete(TaskState state) => state is TaskState.Ours or TaskState.Disabled;

	private static bool IsCurrentUser(string principal)
	{
		var wanted = principal.Trim();
		try
		{
			using var identity = WindowsIdentity.GetCurrent();
			if (string.Equals(wanted, identity.User?.Value, StringComparison.OrdinalIgnoreCase)) return true;
			if (string.Equals(wanted, identity.Name, StringComparison.OrdinalIgnoreCase)) return true;
		}
		catch (Exception) { /* fall through to the environment form */ }
		if (string.Equals(wanted, $"{Environment.UserDomainName}\\{Environment.UserName}",
						  StringComparison.OrdinalIgnoreCase)) return true;
		// The bare name only on a machine that is not in a domain. "admin" is one account here
		// and a different one in DOMAIN\admin, and calling the second one ours is what the whole
		// TaskState.Foreign branch exists to prevent: Enable would overwrite somebody else's task
		// without asking, and Uninstall would delete it.
		return string.Equals(Environment.UserDomainName, Environment.MachineName,
							 StringComparison.OrdinalIgnoreCase)
			&& string.Equals(wanted, Environment.UserName, StringComparison.OrdinalIgnoreCase);
	}

	/// <summary>
	/// True when a task exists, starts this executable for this account and is actually able to
	/// start. The task alone is not enough: it holds an absolute path, so after the exe is moved
	/// the task still exists and points at nothing.
	/// </summary>
	public static bool IsEnabled => State(out _, out _) == TaskState.Ours;

	/// <summary>True when a task exists but launches some other path — a moved or copied exe.</summary>
	public static bool PointsElsewhere(out string command) =>
		State(out command, out _) == TaskState.Foreign && command is not null;

	internal static bool CanEnable(TaskState state, string command, string confirmedCommand) =>
		state is TaskState.None or TaskState.Ours or TaskState.Disabled ||
		state == TaskState.Foreign && !string.IsNullOrEmpty(command) && command == confirmedCommand;

	/// <param name="confirmedCommand">
	/// The exact command the user agreed to replace, or null. Check it against the task
	/// read after the installation checks, since another copy can change the task meanwhile.
	/// </param>
	/// <param name="smartctl">Configured path to smartctl.exe, exactly as <c>--once</c> and the
	/// diagnostics window check it. Leaving it out here meant the one place that actually grants
	/// the elevation checked less than the two places that only report on it: a smartctl.exe
	/// redirected by TrayMon.json into a folder anybody can write gets our elevated token on the
	/// first RAID poll.</param>
	public static bool Enable(string confirmedCommand, string smartctl, out string error, string legacyExecutable = null)
	{
		error = null;
		if (ExePath is null) { error = NoApphost; return false; }

		// A task started with the highest available token and no prompt is exactly the asset an
		// unprivileged process would like to point somewhere else. If anything in the load path
		// lets somebody but an administrator write, creating that task hands them elevation.
		if (InstallUnsafe(smartctl, out var what))
		{
			error =
				$"{what}\n" +
				$"Задача запускает {Product.Name} с правами администратора и без запроса UAC, поэтому\n" +
				"любой процесс этого пользователя смог бы подменить файл и получить эти права.\n" +
				$"Перенесите программу в %ProgramFiles%\\{Product.Name} и включите автозапуск оттуда.";
			return false;
		}
		// A check that could not run is not a check that passed. It used to fail open here and
		// merely add a caveat to the confirmation, which made "проверено" and "не проверялось"
		// look the same in the one place where the program grants standing elevation.
		if (LastCheckError is not null)
		{
			error =
				"Права на папку программы прочитать не удалось: " + LastCheckError + ".\n" +
				"Задача даёт постоянный запуск с повышением без запроса UAC, поэтому она не\n" +
				"создаётся, пока не подтверждено, что писать в папку может только администратор.";
			return false;
		}

		var state = StateFor(ExePath, legacyExecutable, out var command, out var reason);
		if (!CanEnable(state, command, confirmedCommand))
		{
			error = state != TaskState.Foreign ? reason :
				$"Существующая задача автозапуска открывает {command ?? "другую программу"}.\n" +
				"Это другая установка или другая учётная запись. Перезаписав задачу,\n" +
				"вы отключите автозапуск той копии.";
			return false;
		}

		try
		{
			dynamic service = Service();
			if (service is null) { error = "планировщик заданий недоступен (Schedule.Service)"; return false; }
			dynamic folder = service.GetFolder("\\");
			folder.RegisterTask(TaskName, TaskXml(), state == TaskState.None ? CreateTask : UpdateTask,
								 null, null, InteractiveToken, null);
			// Read back: RegisterTask succeeding is not the same as a task that will start, and the
			// menu tick has to follow what the scheduler actually holds.
			var after = State(out _, out var note);
			if (after == TaskState.Ours) return true;
			error = "задача создана, но проверка вернула «" + (note ?? after.ToString()) + "»";
			return false;
		}
		catch (Exception ex)
		{
			error = ex.Message;
			return false;
		}
	}

	public static bool Disable(out string error, string legacyExecutable = null)
	{
		error = null;
		var state = StateFor(ExePath, legacyExecutable, out _, out var reason);
		if (state == TaskState.None) return true;
		if (!CanDelete(state))
		{
			error = $"задача автозапуска оставлена: {reason}";
			return false;
		}
		try
		{
			dynamic service = Service();
			if (service is null) { error = "планировщик заданий недоступен (Schedule.Service)"; return false; }
			dynamic folder = service.GetFolder("\\");
			folder.DeleteTask(TaskName, 0);
			return true;
		}
		catch (Exception ex)
		{
			error = ex.Message;
			return false;
		}
	}

	/// <summary>Creates (or replaces) a shortcut to the executable.</summary>
	public static bool CreateShortcut(string folder, out string path, out string error)
	{
		path = Path.Combine(folder, Product.Name + ".lnk");
		error = null;
		if (ExePath is null) { error = NoApphost; return false; }
		try
		{
			var shellType = Type.GetTypeFromProgID("WScript.Shell");
			if (shellType is null) { error = "WScript.Shell недоступен"; return false; }

			dynamic shell = Activator.CreateInstance(shellType);
			if (File.Exists(path) && !string.Equals(ShortcutTarget(path), ExePath, StringComparison.OrdinalIgnoreCase))
			{
				path = Path.Combine(folder, AlternateShortcut);
				if (File.Exists(path) && !string.Equals(ShortcutTarget(path), ExePath, StringComparison.OrdinalIgnoreCase))
				{
					error = "оба имени ярлыка уже заняты другой установкой";
					return false;
				}
			}
			dynamic link = shell.CreateShortcut(path);
			link.TargetPath = ExePath;
			link.Arguments = "";
			link.WorkingDirectory = Path.GetDirectoryName(ExePath);
			link.Description = Product.Name + " — датчики компьютера в области уведомлений";
			link.IconLocation = ExePath + ",0";
			link.Save();
			dynamic saved = shell.CreateShortcut(path);
			if (string.Equals((string)saved.TargetPath, ExePath, StringComparison.OrdinalIgnoreCase) &&
				string.IsNullOrEmpty((string)saved.Arguments)) return true;
			error = "параметры созданного ярлыка не подтверждены";
			return false;
		}
		catch (Exception ex)
		{
			error = ex.Message;
			return false;
		}
	}

	private const string AlternateShortcut = Product.Name + " (эта установка).lnk";

	public static string ShortcutPath => Path.Combine(
		Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), Product.Name + ".lnk");

	/// <summary>
	/// Undoes everything the program is able to create: the scheduled task, the desktop
	/// shortcut and the tray positions Windows remembers for our icons. The settings file is
	/// left to the caller to ask about. Returns a line per action for the report.
	///
	/// The caller removes the icons from the tray first: the registry entries are keyed by
	/// "path to exe + GUID", and an icon still registered gets its entry written back the moment
	/// the shell notices it go.
	/// </summary>
	public static List<string> Uninstall(bool alsoSettings)
	{
		var report = new List<string>();

		switch (State(out var command, out var note))
		{
			case TaskState.None:
				report.Add("Задачи планировщика не было");
				break;
			case TaskState.Unreadable:
				report.Add("Задача планировщика: прочитать не удалось — " + note);
				break;
			case TaskState.Foreign:
			case TaskState.Broken:
				report.Add("Задача планировщика оставлена: " + note);
				break;
			default:
				report.Add(Disable(out var taskError)
					? "Задача планировщика удалена"
					: "Задача планировщика: " + taskError);
				break;
		}

		foreach (var shortcut in new[] { ShortcutPath, Path.Combine(Path.GetDirectoryName(ShortcutPath), AlternateShortcut) })
		{
			try
			{
				if (!File.Exists(shortcut)) continue;
				if (ExePath is not null &&
					string.Equals(ShortcutTarget(shortcut), ExePath, StringComparison.OrdinalIgnoreCase))
				{
					File.Delete(shortcut);
					report.Add("Ярлык удалён: " + Path.GetFileName(shortcut));
				}
				else report.Add("Ярлык оставлен: принадлежность этой установке не подтверждена (" + Path.GetFileName(shortcut) + ")");
			}
			catch (Exception ex) { report.Add("Ярлык: " + ex.Message); }
		}

		report.Add(ForgetTrayPositions());

		if (alsoSettings)
		{
			try
			{
				if (File.Exists(Config.Path)) { File.Delete(Config.Path); report.Add("TrayMon.json удалён"); }
				else report.Add("TrayMon.json не найден");
			}
			catch (Exception ex) { report.Add("TrayMon.json: " + ex.Message); }
		}
		else report.Add("TrayMon.json оставлен на месте");

		return report;
	}

	/// <summary>What a .lnk actually points at, or null when it cannot be read. A file called
	/// TrayMon.lnk is not proof that it is ours.</summary>
	private static string ShortcutTarget(string path)
	{
		try
		{
			var shellType = Type.GetTypeFromProgID("WScript.Shell");
			if (shellType is null) return null;
			dynamic shell = Activator.CreateInstance(shellType);
			dynamic link = shell.CreateShortcut(path);
			string target = link.TargetPath;
			return string.IsNullOrWhiteSpace(target) ? null : target.Trim().Trim('"');
		}
		catch (Exception) { return null; }
	}

	[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
	private static extern int SHGetKnownFolderPath([MarshalAs(UnmanagedType.LPStruct)] Guid id,
												   uint flags, IntPtr token, out IntPtr path);

	[DllImport("ole32.dll")]
	private static extern void CoTaskMemFree(IntPtr memory);

	/// <summary>
	/// Removes the per-icon tray settings Windows keeps for this executable. They are keyed by
	/// "path to exe + GUID", so leaving them behind means a reinstall inherits the visibility
	/// of icons the user hid months ago.
	///
	/// The stored path is not always absolute: Windows 11 writes it relative to a known folder,
	/// as "{6D809377-...}\TrayMon\TrayMon.exe" for anything under Program Files. Comparing that
	/// literally against our own path reported "0 entries removed" in precisely the folder the
	/// README tells people to install into.
	/// </summary>
	private static string ForgetTrayPositions()
	{
		var removed = 0;
		if (ExePath is null) return "Позиции значков: путь к exe не определён — ничего не удалено";
		try
		{
			using var root = Registry.CurrentUser.OpenSubKey(@"Control Panel\NotifyIconSettings", writable: true);
			// The key is a Windows 11 mechanism. Windows 10 and Server 2019-2022 keep the same
			// state inside TrayNotify\IconStreams, in an undocumented binary blob nothing here
			// will touch — so say that, rather than reporting a clean sweep of nothing.
			if (root is null) return "Позиции значков: этой версии Windows такого ключа нет — чистить нечего";
			foreach (var name in root.GetSubKeyNames())
			{

				using (var item = root.OpenSubKey(name))
					if (!MatchesTrayRegistration(item?.GetValue("ExecutablePath") as string,
												 item?.GetValue("IconGuid"), ExePath)) continue;
				root.DeleteSubKeyTree(name, throwOnMissingSubKey: false);
				removed++;
			}
		}
		catch (Exception ex)
		{
			// Nothing here is essential; a leftover key costs the user nothing but tidiness.
			return "Позиции значков: " + ex.Message;
		}
		return $"Позиции значков в реестре: удалено записей — {removed.ToString(System.Globalization.CultureInfo.InvariantCulture)}";
	}

	/// <summary>Turns "{known-folder GUID}\rest\of\path" into a real path; anything else is returned as is.</summary>
	internal static bool MatchesTrayRegistration(string pathValue, object guidValue, string executable)
	{
		if (executable is null || !string.Equals(Expand(pathValue), executable, StringComparison.OrdinalIgnoreCase))
			return false;
		if (guidValue is byte[] { Length: 16 } bytes) return TrayApp.OwnsIconGuid(new Guid(bytes));
		return Guid.TryParse(guidValue as string, out var guid) && TrayApp.OwnsIconGuid(guid);
	}

	private static string Expand(string stored)
	{
		if (string.IsNullOrEmpty(stored) || stored[0] != '{') return stored;
		var close = stored.IndexOf('}');
		if (close < 0 || !Guid.TryParse(stored.Substring(0, close + 1), out var folderId)) return stored;

		var buffer = IntPtr.Zero;
		try
		{
			if (SHGetKnownFolderPath(folderId, 0, IntPtr.Zero, out buffer) != 0) return stored;
			var root = Marshal.PtrToStringUni(buffer);
			if (string.IsNullOrEmpty(root)) return stored;
			return Path.Combine(root, stored.Substring(close + 1).TrimStart('\\'));
		}
		catch (Exception) { return stored; }
		finally { if (buffer != IntPtr.Zero) CoTaskMemFree(buffer); }
	}

	/// <summary>
	/// Why the last permission check on this thread could not establish the permissions.
	/// Enable refuses to create the autostart task when the check reports an error, and
	/// diagnostics show the reason.
	/// </summary>
	[field: ThreadStatic]
	public static string LastCheckError { get; private set; }

	internal readonly record struct PathCheck(bool Writable, string Who, string Error);

	internal static PathCheck CheckFolder(string path)
	{
		var writable = WritableByNonAdmins(path, out var who);
		return new(writable, who, LastCheckError);
	}

	internal static PathCheck CheckFile(string path)
	{
		var writable = UnsafeToRun(path, out var who);
		return new(writable, who, LastCheckError);
	}

	/// <summary>Unknown permissions never establish the deliberate writable-install exception.</summary>
	internal static string ExternalRefusal(PathCheck install, PathCheck target)
	{
		if (install.Writable) return null;
		if (install.Error is not null) return "не удалось проверить папку программы: " + install.Error;
		if (target.Error is not null) return "не удалось проверить внешний путь: " + target.Error;
		return target.Writable ? "внешний путь может изменить " + target.Who : null;
	}

	// Inherit-only ACEs may still carry the unmapped Win32 generic bits.
	private const FileSystemRights GenericAll = (FileSystemRights)0x10000000;
	private const FileSystemRights GenericWrite = (FileSystemRights)0x40000000;

	/// <summary>Rights on the folder itself that let somebody replace what is in it.</summary>
	private const FileSystemRights DangerousHere =
		FileSystemRights.WriteData | FileSystemRights.AppendData | FileSystemRights.Delete | FileSystemRights.DeleteSubdirectoriesAndFiles |
		FileSystemRights.ChangePermissions | FileSystemRights.TakeOwnership | GenericAll | GenericWrite;

	/// <summary>
	/// Rights on a *parent* that let somebody replace the whole folder. Deliberately narrower:
	/// the root of a volume grants ordinary users AppendData by default, so applying the mask
	/// above to ancestors would declare %ProgramFiles%\TrayMon unsafe on every machine.
	/// </summary>
	private const FileSystemRights DangerousAbove =
		FileSystemRights.Delete | FileSystemRights.DeleteSubdirectoriesAndFiles | FileSystemRights.ChangePermissions |
		FileSystemRights.TakeOwnership | GenericAll;

	/// <summary>
	/// Whether anyone outside the administrative accounts may write into a folder — or replace
	/// the folder itself. Used before granting the folder a prompt-free elevated launch.
	///
	/// Ancestors are walked to the root of the volume. Checking only the folder itself missed
	/// the obvious move: D:\Tools\TrayMon can carry a perfect ACL and still be renamed out of
	/// the way, and a replacement put in its place, by anyone who may write into D:\Tools.
	/// </summary>
	/// <remarks>
	/// The walk follows the path as written, so a junction or a symbolic link in it is checked too:
	/// <c>D:\Apps</c> pointing at <c>E:\Shared\tools</c> used to pass on the ACLs of <c>D:\</c>,
	/// while whoever may rename things in <c>E:\Shared</c> could swap the executable after the task
	/// was created. Both chains are walked, and a path whose real location cannot be found out is
	/// treated like an ACL that cannot be read.
	/// </remarks>
	public static bool WritableByNonAdmins(string folder, out string who, bool includeFutureChildren = false)
	{
		who = null;
		LastCheckError = null;
		if (string.IsNullOrWhiteSpace(folder))
		{
			LastCheckError = "Не указана папка для проверки прав.";
			return false;
		}
		try
		{
			if (LooseChain(folder, out who, includeFutureChildren)) return true;
			var real = FinalPath(folder);
			if (real is null)
			{
				LastCheckError = "не удалось узнать, куда на самом деле ведёт путь " + folder;
				return false;
			}
			if (Same(real, folder) || !LooseChain(real, out var realWho, includeFutureChildren)) return false;
			who = $"{realWho} — путь ведёт в {real}";
			return true;
		}
		catch (Exception ex)
		{
			// The return value reports observed write access. Keep the error for callers
			// that require proof that the folder is protected.
			LastCheckError = ex.GetType().Name + ": " + ex.Message;
			return false;
		}
	}

	/// <summary>The folder and every folder above it, as written.</summary>
	private static bool LooseChain(string folder, out string who, bool includeFutureChildren)
	{
		who = null;
		var here = true;
		for (var dir = new DirectoryInfo(folder); dir is not null; dir = dir.Parent, here = false)
		{
			if (!Loose(dir, !here, out var identity, here && includeFutureChildren)) continue;
			who = here ? identity : $"{identity} — в родительской папке {dir.FullName}";
			return true;
		}
		return false;
	}

	private const uint FileReadAttributes = 0x80, ShareAll = 7, OpenExistingFile = 3;
	private const uint BackupSemantics = 0x02000000;   // lets CreateFile open a directory

	[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
	private static extern IntPtr CreateFileW(string name, uint access, uint share, IntPtr security,
											 uint disposition, uint flags, IntPtr template);

	[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
	private static extern uint GetFinalPathNameByHandleW(IntPtr handle, [Out] char[] path, uint length, uint flags);

	[DllImport("kernel32.dll")]
	[return: MarshalAs(UnmanagedType.Bool)]
	private static extern bool CloseHandle(IntPtr handle);

	/// <summary>Where a path really leads once every junction and symbolic link in it is followed,
	/// or null when that cannot be found out.</summary>
	private static string FinalPath(string path)
	{
		var handle = CreateFileW(path, FileReadAttributes, ShareAll, IntPtr.Zero, OpenExistingFile,
								 BackupSemantics, IntPtr.Zero);
		if (handle == IntPtr.Zero || handle == new IntPtr(-1)) return null;
		try
		{
			var buffer = new char[1024];
			var length = GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Length, 0);
			if (length == 0 || length >= buffer.Length) return null;
			var text = new string(buffer, 0, (int)length);
			if (text.StartsWith(@"\\?\UNC\", StringComparison.Ordinal)) return @"\\" + text.Substring(8);
			return text.StartsWith(@"\\?\", StringComparison.Ordinal) ? text.Substring(4) : text;
		}
		finally { CloseHandle(handle); }
	}

	private static bool Same(string a, string b) =>
		string.Equals(Path.GetFullPath(a).TrimEnd('\\'), Path.GetFullPath(b).TrimEnd('\\'),
					  StringComparison.OrdinalIgnoreCase);

	/// <summary>
	/// Whether this file could be replaced by somebody who is not an administrator — either
	/// because of its own ACL or because of the folders above it.
	///
	/// Checking the folder alone was not enough: a folder can carry a perfect ACL while the exe,
	/// a DLL beside it or the settings file inside it grants Modify to Users, which is all it takes
	/// to have the autostart task launch somebody else's code with an elevated token.
	/// </summary>
	public static bool UnsafeToRun(string file, out string who)
	{
		who = null;
		try
		{
			ArgumentException.ThrowIfNullOrWhiteSpace(file);
			file = Path.GetFullPath(file);
		}
		catch (Exception ex) { LastCheckError = ex.Message; return false; }
		if (WritableByNonAdmins(Path.GetDirectoryName(file), out var folderWho, includeFutureChildren: true))
		{
			who = folderWho;
			return true;
		}
		var folderError = LastCheckError;
		try
		{
			var info = new FileInfo(file);
			if (info.Exists && LooseFile(info, out var fileWho))
			{
				who = $"{fileWho} — у самого файла {info.Name}";
				return true;
			}
			// A symbolic link to a file elsewhere: what can replace it is the folder it leads to.
			if (info.Exists)
			{
				var real = FinalPath(file);
				if (real is null)
				{
					LastCheckError = folderError ?? "не удалось узнать, куда на самом деле ведёт " + file;
					return false;
				}
				if (!Same(real, file) && WritableByNonAdmins(Path.GetDirectoryName(real), out var realWho, includeFutureChildren: true))
				{
					who = $"{realWho} — файл ведёт в {real}";
					return true;
				}
				folderError ??= LastCheckError;
			}
		}
		catch (Exception ex)
		{
			LastCheckError = folderError ?? ex.GetType().Name + ": " + ex.Message;
			return false;
		}
		LastCheckError = folderError;
		return false;
	}

	/// <summary>
	/// The whole load path of this installation: the executable, everything loaded beside it, the
	/// settings file that can redirect an external tool, and that tool itself.
	/// </summary>
	/// <param name="smartctl">Configured path to smartctl.exe, or null when the built-in one is
	/// used. It is started by a process holding an elevated token, so where it lives matters as
	/// much as where TrayMon lives.</param>
	public static bool InstallUnsafe(string smartctl, out string what)
	{
		what = null;
		var errors = new List<string>();
		var folder = ExePath is null ? AppContext.BaseDirectory : Path.GetDirectoryName(ExePath);

		if (WritableByNonAdmins(folder, out var who, includeFutureChildren: true))
		{
			what = $"Папка {folder} доступна на запись ({who}).";
			return true;
		}
		if (LastCheckError is not null) errors.Add(LastCheckError);

		foreach (var file in LoadPath(folder, smartctl, errors))
		{
			if (!UnsafeToRun(file, out var fileWho))
			{
				if (LastCheckError is not null) errors.Add(LastCheckError);
				continue;
			}
			what = $"Файл {file} может изменить {fileWho}.";
			LastCheckError = null;
			return true;
		}

		LastCheckError = errors.Count > 0 ? errors[0] : null;
		return false;
	}

	/// <summary>The files <see cref="InstallUnsafe"/> speaks for. One list, so that what is
	/// reported about them cannot drift away from what is checked.</summary>
	private static List<string> LoadPath(string folder, string smartctl, List<string> errors)
	{
		var files = new List<string>();
		if (ExePath is not null) files.Add(ExePath);
		if (File.Exists(Config.Path)) files.Add(Config.Path);
		try
		{
			var tool = HddSensor.PathOf(smartctl);
			if (!string.IsNullOrWhiteSpace(smartctl) || File.Exists(tool)) files.Add(tool);
			var provider = Path.Combine(folder, Product.Name + ".Provider.exe");
			if (File.Exists(provider)) files.Add(provider);
			files.AddRange(Directory.EnumerateFiles(folder, "*.dll"));
			var executableName = Path.GetFileNameWithoutExtension(ExePath) ?? Product.Name;
			files.AddRange(Directory.EnumerateFiles(folder, executableName + ".*.json"));
		}
		catch (Exception ex) { errors?.Add(ex.GetType().Name + ": " + ex.Message); }
		return files;
	}

	/// <summary>
	/// The files of the load path that belong to none of the administrative accounts, by owner.
	/// <see cref="OwnerOf"/> one level down, and reported rather than enforced for the same reason:
	/// the owner of a file can grant themselves the write its ACL withholds, and the ACL check
	/// above cannot see that — but whether an arbitrary SID is an administrator cannot be decided
	/// from here either. Until this, a file's owner was neither checked nor shown.
	/// </summary>
	public static Dictionary<string, List<string>> ForeignOwners(string smartctl)
	{
		var found = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
		var folder = ExePath is null ? AppContext.BaseDirectory : Path.GetDirectoryName(ExePath);
		foreach (var file in LoadPath(folder, smartctl, errors: null))
		{
			try
			{
				var info = new FileInfo(file);
				if (!info.Exists) continue;
				var owner = info.GetAccessControl(AccessControlSections.Owner).GetOwner(typeof(SecurityIdentifier));
				if (owner is not SecurityIdentifier sid || Trusted(sid)) continue;
				var who = Describe(sid);
				if (!found.TryGetValue(who, out var files)) found[who] = files = new List<string>();
				files.Add(info.Name);
			}
			catch (Exception) { /* an owner that cannot be read is nobody's to report */ }
		}
		return found;
	}

	private static bool LooseFile(FileInfo file, out string who)
	{
		who = null;
		var rules = file
			.GetAccessControl(AccessControlSections.Access)
			.GetAccessRules(true, true, typeof(SecurityIdentifier));

		foreach (FileSystemAccessRule rule in rules)
		{
			if (rule.AccessControlType != AccessControlType.Allow) continue;
			if ((rule.FileSystemRights & DangerousHere) == 0) continue;
			if (rule.IdentityReference is not SecurityIdentifier sid || Trusted(sid)) continue;
			who = Describe(sid);
			return true;
		}
		return false;
	}

	private static bool Loose(DirectoryInfo dir, bool ancestor, out string who, bool includeFutureChildren)
	{
		who = null;
		var rules = dir
			.GetAccessControl(AccessControlSections.Access)
			.GetAccessRules(true, true, typeof(SecurityIdentifier));

		foreach (FileSystemAccessRule rule in rules)
		{
			if (!DangerousRule(rule, ancestor, includeFutureChildren)) continue;
			var sid = (SecurityIdentifier)rule.IdentityReference;
			who = Describe(sid);
			return true;
		}
		return false;
	}

	internal static bool DangerousRule(FileSystemAccessRule rule, bool ancestor, bool includeFutureChildren)
	{
		if (rule.AccessControlType != AccessControlType.Allow) return false;
		if ((rule.PropagationFlags & PropagationFlags.InheritOnly) != 0 &&
			(!includeFutureChildren || rule.InheritanceFlags == InheritanceFlags.None)) return false;
		return (rule.FileSystemRights & (ancestor ? DangerousAbove : DangerousHere)) != 0 &&
			rule.IdentityReference is SecurityIdentifier sid && !Trusted(sid);
	}

	/// <summary>
	/// Who owns the folder. An owner holds WRITE_DAC implicitly — without a single Allow entry
	/// naming them — so they can grant themselves everything at any moment. This is reported
	/// rather than enforced: on a normally installed machine the owner is the administrator
	/// account that created the folder, and there is no cheap, reliable way from here to decide
	/// whether an arbitrary SID is an administrator. Refusing on that guess would break autostart
	/// for ordinary installations, which is worse than saying who it is and letting the person
	/// with the elevated console decide.
	/// </summary>
	public static string OwnerOf(string folder)
	{
		try
		{
			if (string.IsNullOrEmpty(folder)) return null;
			var owner = new DirectoryInfo(folder)
				.GetAccessControl(AccessControlSections.Owner)
				.GetOwner(typeof(SecurityIdentifier));
			return owner is SecurityIdentifier sid ? Describe(sid) : null;
		}
		catch (Exception) { return null; }
	}

	private static bool Trusted(SecurityIdentifier sid) =>
		sid.IsWellKnown(WellKnownSidType.BuiltinAdministratorsSid) ||
		sid.IsWellKnown(WellKnownSidType.LocalSystemSid) ||
		// A placeholder, not an account: no token carries it, so an entry naming it grants nothing
		// on the object it sits on. What it turns into on a child is an entry for that child's
		// owner by SID — which is judged here like any other.
		sid.IsWellKnown(WellKnownSidType.CreatorOwnerSid) ||
		// TrustedInstaller owns most of %ProgramFiles%.
		sid.Value == "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

	private static string Describe(SecurityIdentifier sid)
	{
		try { return sid.Translate(typeof(NTAccount)).Value; }
		catch (Exception) { return sid.Value; }
	}

	/// <summary>
	/// Interactive logon trigger for the current user, highest privileges, no time limit,
	/// and a few restarts in case the sensor driver is not ready right after logon.
	///
	/// The account is written as a SID rather than as DOMAIN\user. The scheduler stores a SID
	/// anyway, and the name form had to be resolved by LookupAccountName first — an extra way to
	/// fail for a renamed account, an AzureAD\… principal, an MSA, or a name in Cyrillic.
	/// Everything that comes from the environment is still escaped: a path containing an
	/// ampersand used to produce a document the scheduler would not parse, and the failure looked
	/// like autostart simply not working.
	/// </summary>
	private static string TaskXml()
	{
		string user;
		using (var identity = WindowsIdentity.GetCurrent())
			user = identity.User?.Value ?? $"{Environment.UserDomainName}\\{Environment.UserName}";
		user = SecurityElement.Escape(user);
		var exe = SecurityElement.Escape(ExePath);
		var task = SecurityElement.Escape(TaskName);
		return $"""
			<?xml version="1.0" encoding="UTF-16"?>
			<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
			  <RegistrationInfo>
			    <Description>Tray monitor: CPU/RAM/GPU load, temperatures and fan speeds.</Description>
			    <URI>\{task}</URI>
			  </RegistrationInfo>
			  <Triggers>
			    <LogonTrigger>
			      <Enabled>true</Enabled>
			      <UserId>{user}</UserId>
			    </LogonTrigger>
			  </Triggers>
			  <Principals>
			    <Principal id="Author">
			      <UserId>{user}</UserId>
			      <LogonType>InteractiveToken</LogonType>
			      <RunLevel>HighestAvailable</RunLevel>
			    </Principal>
			  </Principals>
			  <Settings>
			    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
			    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
			    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
			    <AllowHardTerminate>true</AllowHardTerminate>
			    <StartWhenAvailable>true</StartWhenAvailable>
			    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
			    <IdleSettings>
			      <StopOnIdleEnd>false</StopOnIdleEnd>
			      <RestartOnIdle>false</RestartOnIdle>
			    </IdleSettings>
			    <AllowStartOnDemand>true</AllowStartOnDemand>
			    <Enabled>true</Enabled>
			    <Hidden>false</Hidden>
			    <RunOnlyIfIdle>false</RunOnlyIfIdle>
			    <DisallowStartOnRemoteAppSession>false</DisallowStartOnRemoteAppSession>
			    <UseUnifiedSchedulingEngine>true</UseUnifiedSchedulingEngine>
			    <WakeToRun>false</WakeToRun>
			    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
			    <!-- 5, not 7. In the scheduler's scale 4-6 is Normal and 7-8 is Below Normal, and
			         a program launched by hand runs at Normal — so the same build behaved
			         differently depending on how it started. Below Normal also means that under a
			         full load of ordinary-priority processes the UI thread only gets a slice from
			         the anti-starvation boost, roughly every four seconds: the icons then show a
			         stale number at exactly the moment somebody is looking at them. The work is
			         the same either way, so this costs nothing. -->
			    <Priority>5</Priority>
			    <RestartOnFailure>
			      <Interval>PT1M</Interval>
			      <Count>3</Count>
			    </RestartOnFailure>
			  </Settings>
			  <Actions Context="Author">
			    <Exec>
			      <Command>{exe}</Command>
			    </Exec>
			  </Actions>
			</Task>
			""";
	}
}
