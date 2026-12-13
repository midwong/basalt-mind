using System.IO;
using System.Text.Json;

namespace BasaltMind;

public sealed class Settings
{
    public bool Topmost { get; set; } = true;
    public bool Collapsed { get; set; }
    public bool AutoStart { get; set; } = true;
    public int? Left { get; set; }
    public int? Top { get; set; }
    public string BaseUrl { get; set; } = "http://127.0.0.1:8080";
    public string ApiKey { get; set; } = "";
    public double Opacity { get; set; } = 0.7;
    public int RefreshMs { get; set; } = 1000;

    public void Save() => SettingsStore.Save(this);
}

/// <summary>设置持久化到 %APPDATA%\BasaltMind\settings.json。</summary>
public static class SettingsStore
{
    private static string FilePath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        "BasaltMind", "settings.json");

    public static Settings Load()
    {
        try
        {
            if (File.Exists(FilePath))
                return JsonSerializer.Deserialize<Settings>(File.ReadAllText(FilePath)) ?? new Settings();
        }
        catch
        {
            // 配置损坏时回退默认值
        }
        return new Settings();
    }

    public static void Save(Settings settings)
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
            File.WriteAllText(FilePath,
                JsonSerializer.Serialize(settings, new JsonSerializerOptions { WriteIndented = true }));
        }
        catch
        {
            // 写不进就算了，不影响运行
        }
    }
}
