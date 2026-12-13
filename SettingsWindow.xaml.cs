using System.Windows;
using MessageBox = System.Windows.MessageBox;

namespace BasaltMind;

public partial class SettingsWindow : Window
{
    private readonly MainWindow _owner;
    private readonly double _opacityAtOpen;

    public SettingsWindow(MainWindow owner)
    {
        InitializeComponent();
        _owner = owner;
        _opacityAtOpen = owner.Opacity;

        var s = App.Settings;
        TxtUrl.Text = s.BaseUrl;
        TxtKey.Password = s.ApiKey;
        SldOpacity.Value = Math.Clamp(s.Opacity, SldOpacity.Minimum, SldOpacity.Maximum);
        SldRefresh.Value = Math.Clamp(s.RefreshMs, SldRefresh.Minimum, SldRefresh.Maximum);
        UpdateLabels();

        // 透明度拖动即时预览，取消时还原
        SldOpacity.ValueChanged += (_, _) =>
        {
            _owner.Opacity = SldOpacity.Value;
            UpdateLabels();
        };
        SldRefresh.ValueChanged += (_, _) => UpdateLabels();
    }

    private void UpdateLabels()
    {
        LblOpacity.Text = $"{SldOpacity.Value * 100:0}%";
        LblRefresh.Text = $"{SldRefresh.Value / 1000.0:0.##} 秒";
    }

    private void Ok_Click(object sender, RoutedEventArgs e)
    {
        var url = TxtUrl.Text.Trim().TrimEnd('/');
        if (!Uri.TryCreate(url, UriKind.Absolute, out _))
        {
            MessageBox.Show("服务地址无效，例如 http://127.0.0.1:8080", "BasaltMind");
            return;
        }

        var s = App.Settings;
        s.BaseUrl = url;
        s.ApiKey = TxtKey.Password.Trim();
        s.Opacity = Math.Round(SldOpacity.Value, 2);
        s.RefreshMs = (int)SldRefresh.Value;
        s.Save();

        _owner.ApplySettings(); // 透明度即时 + 地址/密钥变更重建流
        DialogResult = true;
    }

    private void Cancel_Click(object sender, RoutedEventArgs e)
    {
        _owner.Opacity = _opacityAtOpen; // 撤销透明度预览
        DialogResult = false;
    }

    private void Close_Click(object sender, RoutedEventArgs e) => Cancel_Click(sender, e);
}
