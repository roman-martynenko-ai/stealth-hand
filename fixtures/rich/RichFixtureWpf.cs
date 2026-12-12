// R2 fixture: WPF RichTextBox + multiline TextBox. Oracle = state.json/manifest.json.
using System; using System.IO; using System.Text; using System.Windows; using System.Windows.Controls; using System.Windows.Documents; using System.Windows.Media; using System.Windows.Threading; using System.Windows.Automation;
class RichFixtureWpf : Window {
    RichTextBox rtb = new RichTextBox(); TextBox tb = new TextBox(); string dir; StringBuilder keys = new StringBuilder();
    static string[][] Seg = new string[][] {
        new[]{"one two ","0","0","0","Segoe UI","10","000000"}, new[]{"BOLDWORD","1","0","0","Segoe UI","10","000000"},
        new[]{" mid two ","0","0","0","Segoe UI","10","000000"}, new[]{"ITALWORD","0","1","0","Segoe UI","10","000000"},
        new[]{" mid ","0","0","0","Segoe UI","10","000000"}, new[]{"UNDERWORD","0","0","1","Segoe UI","10","000000"},
        new[]{" mid ","0","0","0","Segoe UI","10","000000"}, new[]{"REDWORD","0","0","0","Arial","14","FF0000"},
        new[]{" end two","0","0","0","Segoe UI","10","000000"} };
    RichFixtureWpf(string d) {
        dir = d; Title = "RichFixWpf"; Width = 600; Height = 400; ShowActivated = false; WindowStartupLocation = WindowStartupLocation.Manual; Left = 100; Top = 100;
        var g = new Grid(); g.RowDefinitions.Add(new RowDefinition()); g.RowDefinitions.Add(new RowDefinition());
        rtb.SetValue(AutomationProperties.AutomationIdProperty, "rtb"); tb.SetValue(AutomationProperties.AutomationIdProperty, "tb");
        tb.AcceptsReturn = true;
        Grid.SetRow(rtb, 0); Grid.SetRow(tb, 1); g.Children.Add(rtb); g.Children.Add(tb); Content = g;
        var p = new Paragraph();
        foreach (var s in Seg) {
            var r = new Run(s[0]); r.FontFamily = new FontFamily(s[4]); r.FontSize = double.Parse(s[5]) * 96.0 / 72.0;
            if (s[1] == "1") r.FontWeight = FontWeights.Bold; if (s[2] == "1") r.FontStyle = FontStyles.Italic; if (s[3] == "1") r.TextDecorations = TextDecorations.Underline;
            r.Foreground = new SolidColorBrush((Color)ColorConverter.ConvertFromString("#" + s[6])); p.Inlines.Add(r);
        }
        rtb.Document = new FlowDocument(p); tb.Text = "one two BOLDWORD mid two\r\nline2 one two";
        rtb.PreviewKeyDown += delegate(object o, System.Windows.Input.KeyEventArgs e) { keys.Append(e.Key + ","); };
        tb.PreviewKeyDown += delegate(object o, System.Windows.Input.KeyEventArgs e) { keys.Append(e.Key + ","); };
        var m = new StringBuilder("{\"segments\":[");
        for (int i = 0; i < Seg.Length; i++) { var s = Seg[i]; if (i > 0) m.Append(","); m.Append("{\"text\":\"" + s[0] + "\",\"bold\":" + (s[1]=="1"?"true":"false") + ",\"italic\":" + (s[2]=="1"?"true":"false") + ",\"underline\":" + (s[3]=="1"?"true":"false") + ",\"font\":\"" + s[4] + "\",\"size\":" + s[5] + ",\"color\":\"" + s[6] + "\"}"); }
        m.Append("]}"); File.WriteAllText(Path.Combine(dir, "manifest.json"), m.ToString());
        var t = new DispatcherTimer(); t.Interval = TimeSpan.FromMilliseconds(100); t.Tick += delegate { Dump(); }; t.Start();
        ContentRendered += delegate { WindowState = WindowState.Minimized; };
    }
    static string J(string s) { return s.Replace("\\","\\\\").Replace("\"","\\\"").Replace("\r","\\r").Replace("\n","\\n"); }
    void Dump() {
        try { string rt = new TextRange(rtb.Document.ContentStart, rtb.Document.ContentEnd).Text; var sel = rtb.Selection; string ss = sel.Text;
            string j = "{\"rtb\":{\"text\":\"" + J(rt) + "\",\"sel\":\"" + J(ss) + "\"},\"tb\":{\"text\":\"" + J(tb.Text) + "\",\"start\":" + tb.SelectionStart + ",\"len\":" + tb.SelectionLength + ",\"sel\":\"" + J(tb.SelectedText) + "\"},\"keys\":\"" + keys + "\"}";
            File.WriteAllText(Path.Combine(dir, "state.tmp"), j); File.Copy(Path.Combine(dir, "state.tmp"), Path.Combine(dir, "state.json"), true); } catch { }
    }
    [STAThread] static void Main(string[] a) { string d = "."; for (int i = 0; i + 1 < a.Length; i++) if (a[i] == "--dir") d = a[i + 1]; new Application().Run(new RichFixtureWpf(d)); }
}
