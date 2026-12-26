using System;
using System.Collections.ObjectModel;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Markup;
using System.Windows.Media;
using Forms = System.Windows.Forms;

static class Notes
{
    const string Accent = "#4F7CFF";
    const string Heading = "Field notes";

    const string View = @"
<Window xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
        Title='Notes' Width='860' Height='560' FontFamily='Segoe UI' FontSize='15' Background='{DynamicResource Page}'>
  <Window.Resources>
    <Style TargetType='Button'>
      <Setter Property='Foreground' Value='White'/><Setter Property='Background' Value='ACCENT'/><Setter Property='Padding' Value='18,9'/>
      <Setter Property='Template'><Setter.Value><ControlTemplate TargetType='Button'>
        <Border x:Name='Edge' Background='{TemplateBinding Background}' CornerRadius='8' Padding='{TemplateBinding Padding}'><ContentPresenter HorizontalAlignment='Center' VerticalAlignment='Center'/></Border>
      </ControlTemplate></Setter.Value></Setter>
    </Style>
    <Style TargetType='ListBoxItem'>
      <Setter Property='Foreground' Value='{DynamicResource Ink}'/>
      <Setter Property='Template'><Setter.Value><ControlTemplate TargetType='ListBoxItem'>
        <Border Background='{DynamicResource Card}' CornerRadius='8' Padding='14,11' Margin='0,0,0,8'><ContentPresenter/></Border>
      </ControlTemplate></Setter.Value></Setter>
    </Style>
  </Window.Resources>
  <Grid Margin='32,26'>
    <Grid.RowDefinitions><RowDefinition Height='Auto'/><RowDefinition Height='Auto'/><RowDefinition/></Grid.RowDefinitions>
    <DockPanel>
      <CheckBox x:Name='Dark' DockPanel.Dock='Right' VerticalAlignment='Center' Content='Dark' Foreground='{DynamicResource Ink}'/>
      <TextBlock Text='HEADING' FontSize='30' FontWeight='SemiBold' Foreground='{DynamicResource Ink}'/>
      <TextBlock x:Name='Count' Margin='14,0,0,5' VerticalAlignment='Bottom' Foreground='{DynamicResource Faint}'/>
    </DockPanel>
    <DockPanel Grid.Row='1' Margin='0,20,0,18'>
      <Button x:Name='Add' DockPanel.Dock='Right' Margin='10,0,0,0' Content='Add note'/>
      <Border Background='{DynamicResource Card}' CornerRadius='8' Padding='10,0'><TextBox x:Name='Text' AutomationProperties.Name='New note' BorderThickness='0' Background='Transparent' Foreground='{DynamicResource Ink}' CaretBrush='{DynamicResource Ink}' VerticalContentAlignment='Center' MinHeight='38'/></Border>
    </DockPanel>
    <ListBox x:Name='List' Grid.Row='2' AutomationProperties.Name='Notes' BorderThickness='0' Background='Transparent' HorizontalContentAlignment='Stretch' ScrollViewer.HorizontalScrollBarVisibility='Disabled'/>
  </Grid>
</Window>";

    [STAThread]
    static void Main(string[] args)
    {
        var file = args.Length > 0 ? args[0] : Path.Combine(Path.GetTempPath(), "notes.txt");
        var window = (Window)XamlReader.Parse(View.Replace("ACCENT", Accent).Replace("HEADING", Heading));
        var notes = new ObservableCollection<string>(File.Exists(file) ? File.ReadAllLines(file) : new string[0]);
        var text = (TextBox)window.FindName("Text");
        var list = (ListBox)window.FindName("List");
        var count = (TextBlock)window.FindName("Count");
        var dark = (CheckBox)window.FindName("Dark");
        var add = (Button)window.FindName("Add");
        list.ItemsSource = notes;

        Action paint = () =>
        {
            Action<string, string> set = (key, color) => window.Resources[key] = new SolidColorBrush((Color)ColorConverter.ConvertFromString(color));
            bool night = dark.IsChecked == true;
            set("Page", night ? "#14171F" : "#F4F6FB");
            set("Card", night ? "#212635" : "#FFFFFF");
            set("Ink", night ? "#EDF0F7" : "#1B2130");
            set("Faint", night ? "#8C95AB" : "#6B7488");
        };
        Action tally = () => count.Text = notes.Count == 1 ? "1 note" : notes.Count + " notes";
        dark.Click += (s, e) => paint();
        add.Click += (s, e) =>
        {
            if (text.Text.Trim() == "") return;
            notes.Insert(0, text.Text.Trim());
            text.Clear();
            text.Focus();
            File.WriteAllLines(file, notes);
            tally();
        };
        text.KeyDown += (s, e) => { if (e.Key == System.Windows.Input.Key.Enter) add.RaiseEvent(new RoutedEventArgs(Button.ClickEvent)); };
        paint();
        tally();

        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var icon = new Forms.NotifyIcon { Icon = System.Drawing.SystemIcons.Application, Text = "Notes", Visible = true };
        icon.ContextMenu = new Forms.ContextMenu(new[]
        {
            new Forms.MenuItem("Open Notes", (s, e) => { window.Show(); window.Activate(); }),
            new Forms.MenuItem("Quit", (s, e) => { icon.Visible = false; app.Shutdown(); }),
        });
        window.Closing += (s, e) => { e.Cancel = true; window.Hide(); };
        window.Loaded += (s, e) => text.Focus();
        Console.WriteLine("notes loaded: " + notes.Count);
        window.Show();
        app.Run();
    }
}
