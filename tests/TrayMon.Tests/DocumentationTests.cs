using System.Text.RegularExpressions;
using Xunit;

namespace TrayMon.Tests;

public sealed class DocumentationTests
{
	[Fact]
	public void LocalMarkdownLinksAndFragmentsResolve()
	{
		var root = new DirectoryInfo(AppContext.BaseDirectory);
		while (root != null && !File.Exists(Path.Combine(root.FullName, "AGENTS.md"))) root = root.Parent;
		Assert.NotNull(root);
		var files = new[] { "README.md", "README.ru.md", "AGENTS.md", "CLAUDE.md", "TrayMonR/README.md", "TrayMonN/README.md" }
			.Select(name => Path.Combine(root.FullName, name))
			.Concat(Directory.GetFiles(Path.Combine(root.FullName, "docs"), "*.md", SearchOption.AllDirectories));
		var anchors = new Dictionary<string, HashSet<string>>();
		foreach (var file in files)
		{
			var body = Regex.Replace(File.ReadAllText(file), @"(?ms)^```.*?^```", "");
			foreach (Match link in Regex.Matches(body, @"\]\(([^()\s]+)\)"))
			{
				var href = link.Groups[1].Value;
				if (Uri.TryCreate(href, UriKind.Absolute, out _)) continue;
				var parts = Uri.UnescapeDataString(href).Split('#', 2);
				var target = parts[0] == "" ? file : Path.GetFullPath(parts[0], Path.GetDirectoryName(file));
				if (Directory.Exists(target) && parts.Length == 1) continue;
				var message = $"{Path.GetFileName(file)} → {href}";
				Assert.True(File.Exists(target), message);
				if (parts.Length == 1) continue;
				if (!anchors.TryGetValue(target, out var names))
				{
					names = new();
					foreach (var heading in File.ReadLines(target).Where(line => line.StartsWith('#')))
					{
						var title = heading.TrimStart('#').Trim().ToLowerInvariant();
						var slug = Regex.Replace(title, @"[^\p{L}\p{N}_ -]", "").Replace(' ', '-');
						names.Add(slug);
					}
					anchors[target] = names;
				}
				Assert.True(names.Contains(parts[1]), message);
			}
		}
	}
}
