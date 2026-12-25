using System.Security.AccessControl;
using System.Security.Principal;
using Xunit;
using State = TrayMon.Autostart.TaskState;

namespace TrayMon.Tests;

public sealed class SetupActionsTests
{
	[Theory]
	[InlineData("D:(A;OICIIO;GA;;;BU)")]
	[InlineData("D:(A;OICIIO;GW;;;AU)")]
	public void FutureFilesInheritUnmappedWritePermissions(string sddl)
	{
		var acl = new DirectorySecurity();
		acl.SetSecurityDescriptorSddlForm(sddl);
		var rule = Assert.Single(acl.GetAccessRules(true, true, typeof(SecurityIdentifier)).Cast<FileSystemAccessRule>());
		Assert.True(Autostart.DangerousRule(rule, false, true));
		Assert.False(Autostart.DangerousRule(rule, true, false));
	}

	[Fact]
	public void EmptyFolderDoesNotEstablishSafety()
	{
		Assert.NotNull(Autostart.CheckFolder("").Error);
		var redactor = new Redactor();
		redactor.Hide("   a  ", "hidden");
		Assert.Equal("data", redactor.Clean("data"));
	}

	[Fact]
	public void SetupChangesOnlyKnownTasks()
	{
		Assert.Equal("enabled", SetupActions.Status(State.Ours));
		Assert.True(Autostart.CanDelete(State.Ours));
		Assert.True(Autostart.CanDelete(State.Disabled));
		Assert.Equal("disabled", SetupActions.Status(State.Disabled));
		Assert.Equal("disabled", SetupActions.Status(State.None));
		Assert.Equal("foreign", SetupActions.Status(State.Foreign));
		Assert.Equal("unknown", SetupActions.Status(State.Broken));
		Assert.Equal("unknown", SetupActions.Status(State.Unreadable));
		foreach (var state in new[] { State.Foreign, State.Broken, State.Unreadable })
		{
			Assert.False(Autostart.CanEnable(state, "same.exe", null));
			Assert.False(Autostart.CanDelete(state));
		}
	}

	[Fact]
	public void ReinstallAcceptsOnlySavedStateAndTools()
	{
		foreach (var name in new[] { "TrayMon.json", "TrayMon.json.bad", "TrayMon.json.1.2.3.conflict",
			"TrayMon.json.abcdef.rollback", "TrayMon.csv", "TrayMon.csv.1", "TrayMon.csv.old",
			"TrayMon.csv.old.3", "smartctl.exe", "drivedb.h" })
			Assert.True(SetupActions.Preserved(name), name);
		foreach (var name in new[] { "TrayMon.json.rollback", "TrayMon.json.x.tmp", "TrayMon.csv.old.exe", "custom.dll" })
			Assert.False(SetupActions.Preserved(name), name);
	}

	[Fact]
	public void ContentsRejectForeignFilesAndJunctions()
	{
		var temp = Directory.CreateTempSubdirectory();
		var folder = temp.CreateSubdirectory("payload");
		var link = Path.Combine(folder.FullName, "link");
		var file = Path.Combine(folder.FullName, "other.exe");
		try
		{
			Assert.Null(SetupActions.CheckContents(folder, false));
			File.WriteAllText(file, "");
			Assert.NotNull(SetupActions.CheckContents(folder, false));
			File.Delete(file);
			using var process = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(
				Path.Combine(Environment.SystemDirectory, "cmd.exe"), $"/d /c mklink /J \"{link}\" \"{temp.FullName}\"")
				{ UseShellExecute = false, CreateNoWindow = true });
			Assert.True(process.WaitForExit(5000));
			Assert.Equal(0, process.ExitCode);
			Assert.Contains("ссылку", SetupActions.CheckContents(folder, true));
		}
		finally
		{
			if (Directory.Exists(link)) Directory.Delete(link);
			File.Delete(file);
			folder.Delete();
			temp.Delete();
		}
	}
}
