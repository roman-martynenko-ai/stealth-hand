// R2 fixture: WinForms RichTextBox + multiline TextBox. Oracle = state.json/manifest.json written by the fixture itself.
using System; using System.Drawing; using System.IO; using System.Text; using System.Windows.Forms;
class RichFixture : Form {
    RichTextBox rtb = new RichTextBox(); TextBox tb = new TextBox(); string dir; StringBuilder keys = new StringBuilder();
    static string[][] Seg = new string[][] {
        // text, bold, italic, underline, font, size, color
        new[]{"one two ","0","0","0","Segoe UI","10","000000"}, new[]{"BOLDWORD","1","0","0","Segoe UI","10","000000"},
        new[]{" mid two ","0","0","0","Segoe UI","10","000000"}, new[]{"ITALWORD","0","1","0","Segoe UI","10","000000"},
        new[]{" mid ","0","0","0","Segoe UI","10","000000"}, new[]{"UNDERWORD","0","0","1","Segoe UI","10","000000"},
        new[]{" mid ","0","0","0","Segoe UI","10","000000"}, new[]{"REDWORD","0","0","0","Arial","14","FF0000"},
        new[]{" end two\nline2 one two","0","0","0","Segoe UI","10","000000"} };
    protected override bool ShowWithoutActivation { get { return true; } }
    RichFixture(string d) {
        dir = d; Text = "RichFix"; Width = 600; Height = 400; StartPosition = FormStartPosition.Manual; Left = 100; Top = 100;
        rtb.Name = "rtb"; rtb.Dock = DockStyle.Top; rtb.Height = 180; rtb.HideSelection = false;
        tb.Name = "tb"; tb.Multiline = true; tb.Dock = DockStyle.Fill; tb.HideSelection = false;
        Controls.Add(tb); Controls.Add(rtb);
        var sb = new StringBuilder();
        foreach (var s in Seg) {
            rtb.SelectionStart = rtb.TextLength; rtb.SelectionLength = 0;
            FontStyle st = FontStyle.Regular; if (s[1] == "1") st |= FontStyle.Bold; if (s[2] == "1") st |= FontStyle.Italic; if (s[3] == "1") st |= FontStyle.Underline;
            rtb.SelectionFont = new Font(s[4], float.Parse(s[5]), st);
            rtb.SelectionColor = ColorTranslator.FromHtml("#" + s[6]); rtb.AppendText(s[0]); sb.Append(s[0]);
        }
        rtb.SelectionStart = 0; rtb.SelectionLength = 0;
        tb.Text = "one two BOLDWORD mid two\r\nline2 one two";
        rtb.KeyDown += delegate(object o, KeyEventArgs e) { keys.Append(e.KeyCode + (e.Shift ? "+S" : "") + ","); };
        tb.KeyDown += delegate(object o, KeyEventArgs e) { keys.Append(e.KeyCode + (e.Shift ? "+S" : "") + ","); };
        var m = new StringBuilder("{\"segments\":[");
        for (int i = 0; i < Seg.Length; i++) { var s = Seg[i]; if (i > 0) m.Append(","); m.Append("{\"text\":\"" + s[0].Replace("\n","\\n") + "\",\"bold\":" + (s[1]=="1"?"true":"false") + ",\"italic\":" + (s[2]=="1"?"true":"false") + ",\"underline\":" + (s[3]=="1"?"true":"false") + ",\"font\":\"" + s[4] + "\",\"size\":" + s[5] + ",\"color\":\"" + s[6] + "\"}"); }
        m.Append("]}"); File.WriteAllText(Path.Combine(dir, "manifest.json"), m.ToString());
        var t = new Timer(); t.Interval = 100; t.Tick += delegate { Dump(); }; t.Start();

    }
    static string J(string s) { return s.Replace("\\","\\\\").Replace("\"","\\\"").Replace("\r","\\r").Replace("\n","\\n"); }
    void Dump() {
        try { string j = "{\"rtb\":{\"text\":\"" + J(rtb.Text) + "\",\"start\":" + rtb.SelectionStart + ",\"len\":" + rtb.SelectionLength + ",\"sel\":\"" + J(rtb.SelectedText) + "\"},\"tb\":{\"text\":\"" + J(tb.Text) + "\",\"start\":" + tb.SelectionStart + ",\"len\":" + tb.SelectionLength + ",\"sel\":\"" + J(tb.SelectedText) + "\"},\"keys\":\"" + keys + "\"}";
            File.WriteAllText(Path.Combine(dir, "state.tmp"), j); File.Copy(Path.Combine(dir, "state.tmp"), Path.Combine(dir, "state.json"), true); } catch { }
    }
    [STAThread] static void Main(string[] a) { string d = "."; for (int i = 0; i + 1 < a.Length; i++) if (a[i] == "--dir") d = a[i + 1]; Application.EnableVisualStyles(); Application.Run(new RichFixture(d)); }
}
