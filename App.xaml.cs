using System.Threading;
using System.Windows;
using Microsoft.Win32;
using Application = System.Windows.Application;
using MessageBox = System.Windows.MessageBox;
using WinForms = System.Windows.Forms;

namespace BasaltMind;

public partial class App : Application
{
    private Mutex? _instanceMutex;
    private WinForms.NotifyIcon? _tray;
    private WinForms.ToolStripMenuItem? _showItem;
    private WinForms.ToolStripMenuItem? _topmostItem;
    private WinForms.ToolStripMenuItem? _autoStartItem;
    private MainWindow? _window;

    public static Settings Settings { get; private set; } = new();

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        _instanceMutex = new Mutex(true, @"Local\BasaltMind.SingleInstance", out bool isNew);
        if (!isNew)
        {
            MessageBox.Show("BasaltMind 已在运行，请看系统托盘。", "BasaltMind");
            Shutdown();
            return;
        }

        Settings = SettingsStore.Load();
        AutoStartHelper.Apply(Settings.AutoStart);

        _window = new MainWindow();
        _window.UiStateChanged += SyncTrayChecks;
        _window.Show();

        InitTray();
        SyncTrayChecks();
    }

    private void InitTray()
    {
        var menu = new WinForms.ContextMenuStrip();

        _showItem = new WinForms.ToolStripMenuItem("显示 / 隐藏");
        _showItem.Click += (_, _) => ToggleWindow();

        _topmostItem = new WinForms.ToolStripMenuItem("窗口置顶");
        _topmostItem.Click += (_, _) => _window?.ToggleTopmost();

        _autoStartItem = new WinForms.ToolStripMenuItem("开机自启");
        _autoStartItem.Click += (_, _) =>
        {
            Settings.AutoStart = !_autoStartItem.Checked;
            AutoStartHelper.Apply(Settings.AutoStart);
            Settings.Save();
            SyncTrayChecks();
        };

        var exitItem = new WinForms.ToolStripMenuItem("退出");
        exitItem.Click += (_, _) => ExitApp();

        menu.Items.AddRange(new WinForms.ToolStripItem[]
        {
            _showItem, _topmostItem, _autoStartItem, new WinForms.ToolStripSeparator(), exitItem,
        });

        _tray = new WinForms.NotifyIcon
        {
            Icon = LoadTrayIcon(),
            Text = "BasaltMind · Basalt 悬浮监控",
            Visible = true,
            ContextMenuStrip = menu,
        };
        _tray.DoubleClick += (_, _) => ToggleWindow();
    }

    private void ToggleWindow()
    {
        if (_window is null) return;
        if (_window.IsVisible) _window.Hide();
        else
        {
            _window.Show();
            _window.Activate();
        }
        SyncTrayChecks();
    }

    private void SyncTrayChecks()
    {
        if (_window is null) return;
        if (_showItem != null) _showItem.Text = _window.IsVisible ? "隐藏窗口" : "显示窗口";
        if (_topmostItem != null) _topmostItem.Checked = _window.Topmost;
        if (_autoStartItem != null) _autoStartItem.Checked = Settings.AutoStart;
    }

    private void ExitApp()
    {
        if (_tray != null)
        {
            _tray.Visible = false;
            _tray.Dispose();
            _tray = null;
        }
        _window?.Close(); // Closed 里会保存设置并停掉 SSE
        Shutdown();
    }

    protected override void OnExit(ExitEventArgs e)
    {
        _tray?.Dispose();
        _instanceMutex?.Dispose();
        base.OnExit(e);
    }

    private static System.Drawing.Icon LoadTrayIcon()
    {
        var rs = Application.GetResourceStream(new Uri("/assets/basalt.ico", UriKind.Relative))
                 ?? throw new InvalidOperationException("找不到托盘图标资源 assets/basalt.ico");
        using var bmp = new System.Drawing.Bitmap(rs.Stream);
        return System.Drawing.Icon.FromHandle(bmp.GetHicon());
    }
}

/// <summary>开机自启：写/删 HKCU\...\Run 下的 BasaltMind 键（无需管理员权限）。</summary>
public static class AutoStartHelper
{
    private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string ValueName = "BasaltMind";

    public static void Apply(bool enable)
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(RunKey, writable: true);
            if (key is null) return;
            if (enable)
            {
                var exe = Environment.ProcessPath;
                if (!string.IsNullOrEmpty(exe)) key.SetValue(ValueName, $"\"{exe}\"");
            }
            else
            {
                key.DeleteValue(ValueName, throwOnMissingValue: false);
            }
        }
        catch
        {
            // 注册表写入失败不应影响主流程
        }
    }
}
