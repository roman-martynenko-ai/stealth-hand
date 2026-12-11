// CUA fixture app (WPF, code-only). Second toolkit: native UIA providers (no MSAA proxy).
// Independent oracle: state.json (atomic) + events.jsonl + manifest.json, like the WinForms fixture.
using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

static class FixtureWpf
{
    static string dir; static int seed; static Random rng; static int seq = 0;
    static Dictionary<string, string> kv = new Dictionary<string, string>();
    static Dictionary<string, int> clicks = new Dictionary<string, int>();
    static TextBlock status; static ListBox lbRef; static ComboBox cbRef;
    static string J(string s) { return "\"" + (s ?? "").Replace("\\", "\\\\").Replace("\"", "\\\"").Replace("\r", "\\r").Replace("\n", "\\n") + "\""; }
    static void Save(string ev, string detail)
    {
        seq++;
        if (status != null) status.Text = "ev=" + ev + ";" + detail;
        var sb = new StringBuilder("{");
        sb.Append("\"seed\":" + seed + ",\"seq\":" + seq + ",\"last_event\":" + J(ev) + ",\"last_detail\":" + J(detail) + ",\"pid\":" + System.Diagnostics.Process.GetCurrentProcess().Id);
        sb.Append(",\"values\":{");
        bool f = true; foreach (var p in kv) { if (!f) sb.Append(","); f = false; sb.Append(J(p.Key) + ":" + J(p.Value)); }
        sb.Append("},\"control_state\":{\"list\":" + J(lbRef == null ? "" : (lbRef.SelectedItem as string)) + ",\"combo\":" + J(cbRef == null ? "" : (cbRef.SelectedItem as string)) + "}");
        sb.Append(",\"clicks\":{");
        f = true; foreach (var p in clicks) { if (!f) sb.Append(","); f = false; sb.Append(J(p.Key) + ":" + p.Value); }
        sb.Append("}}");
        var tmp = Path.Combine(dir, "state.json.tmp"); var fin = Path.Combine(dir, "state.json");
        File.WriteAllText(tmp, sb.ToString(), new UTF8Encoding(false));
        if (File.Exists(fin)) File.Delete(fin);
        File.Move(tmp, fin);
        File.AppendAllText(Path.Combine(dir, "events.jsonl"), "{\"seq\":" + seq + ",\"unix_ms\":" + DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + ",\"event\":" + J(ev) + ",\"detail\":" + J(detail) + "}\n", new UTF8Encoding(false));
    }
    static string[] words = { "Alpha","Bravo","Cedar","Delta","Ember","Fjord","Garnet","Harbor","Indigo","Juniper","Krypton","Lumen","Magnet","Nimbus","Onyx","Pylon","Quartz","Raven","Sable","Tundra","Umber","Vertex","Willow","Xenon","Yonder","Zephyr" };
    static HashSet<string> usedW = new HashSet<string>();
    static string W() { string w; do { w = words[rng.Next(words.Length)] + rng.Next(10, 99); } while (!usedW.Add(w)); return w; }
    static void Tag(FrameworkElement e, string id, string name) { AutomationProperties.SetAutomationId(e, id); AutomationProperties.SetName(e, name); }

    [STAThread]
    static void Main(string[] args)
    {
        dir = "."; seed = 1;
        for (int i = 0; i < args.Length - 1; i++) { if (args[i] == "--seed") seed = int.Parse(args[i + 1]); if (args[i] == "--dir") dir = args[i + 1]; }
        Directory.CreateDirectory(dir);
        rng = new Random(seed);
        var win = new Window(); win.ShowActivated = false; win.Activated += delegate { try { File.AppendAllText(Path.Combine(dir, "activated.log"), DateTime.Now.ToString("HH:mm:ss.fff") + " Activated focus=" + System.Windows.Input.Keyboard.FocusedElement + "\n" + Environment.StackTrace + "\n"); } catch { } };
        win.SourceInitialized += delegate { if ((Environment.GetEnvironmentVariable("CUA_FIXTURE_NOACT") == "1" || Array.IndexOf(Environment.GetCommandLineArgs(), "--noact") >= 0)) { var h = new System.Windows.Interop.WindowInteropHelper(win).Handle; NoAct.Set(h); } };
        win.Title = "CUAWpf-" + seed.ToString("x") + "-" + rng.Next(1000, 9999);
        win.Width = 760; win.Height = 520; win.WindowStartupLocation = WindowStartupLocation.Manual;
        win.Left = 100 + rng.Next(0, 200); win.Top = 80 + rng.Next(0, 100);
        var cv = new Canvas(); win.Content = cv;
        var man = new StringBuilder("{\"seed\":" + seed + ",\"title\":" + J(win.Title) + ",\"toolkit\":\"wpf\"");
        // Buttons
        man.Append(",\"buttons\":[");
        for (int k = 0; k < 6; k++)
        {
            string lab = W(), id = "btn_" + rng.Next(0x1000, 0xffff).ToString("x");
            var b = new Button(); b.Content = lab; Tag(b, id, lab); b.Width = 120; b.Height = 30;
            Canvas.SetLeft(b, 12 + (k % 3) * 130); Canvas.SetTop(b, 12 + (k / 3) * 40);
            string cap = lab, cid = id;
            b.Click += delegate { int c; clicks.TryGetValue(cid, out c); clicks[cid] = c + 1; Save("click", cap); };
            cv.Children.Add(b);
            if (k > 0) man.Append(",");
            man.Append("{\"label\":" + J(lab) + ",\"id\":" + J(id) + "}");
        }
        man.Append("]");
        // Text box
        string tlab = W(), tid = "txt_" + rng.Next(0x1000, 0xffff).ToString("x");
        var tb = new TextBox(); Tag(tb, tid, tlab); tb.Width = 240; tb.Height = 24; Canvas.SetLeft(tb, 120); Canvas.SetTop(tb, 100);
        tb.TextChanged += delegate { kv["text"] = tb.Text; Save("text", tb.Text); };
        cv.Children.Add(tb);
        man.Append(",\"textbox\":{\"label\":" + J(tlab) + ",\"id\":" + J(tid) + "}");
        // Checkboxes
        man.Append(",\"checkboxes\":[");
        for (int k = 0; k < 3; k++)
        {
            string lab = W(), id = "chk_" + rng.Next(0x1000, 0xffff).ToString("x");
            var c = new CheckBox(); c.Content = lab; Tag(c, id, lab); Canvas.SetLeft(c, 12 + k * 160); Canvas.SetTop(c, 134);
            string key = "check:" + id; kv[key] = "false";
            c.Checked += delegate { kv[key] = "true"; Save("check", key + "=true"); };
            c.Unchecked += delegate { kv[key] = "false"; Save("check", key + "=false"); };
            cv.Children.Add(c);
            if (k > 0) man.Append(",");
            man.Append("{\"label\":" + J(lab) + ",\"id\":" + J(id) + "}");
        }
        man.Append("]");
        // Combo
        string clab = W(), cmid = "cmb_" + rng.Next(0x1000, 0xffff).ToString("x");
        var cb = new ComboBox(); Tag(cb, cmid, clab); cb.Width = 200; cb.Height = 24; Canvas.SetLeft(cb, 120); Canvas.SetTop(cb, 166);
        var items = new List<string>(); for (int k = 0; k < 6; k++) items.Add(W());
        foreach (var it in items) cb.Items.Add(it);
        cb.SelectionChanged += delegate { if (cb.SelectedItem != null) { kv["combo"] = (string)cb.SelectedItem; Save("combo", (string)cb.SelectedItem); } };
        cv.Children.Add(cb);
        man.Append(",\"combo\":{\"label\":" + J(clab) + ",\"id\":" + J(cmid) + ",\"items\":[");
        for (int k = 0; k < items.Count; k++) { if (k > 0) man.Append(","); man.Append(J(items[k])); }
        man.Append("]}");
        // List
        string llab = W(), lid = "lst_" + rng.Next(0x1000, 0xffff).ToString("x");
        var lb = new ListBox(); Tag(lb, lid, llab); lb.Width = 200; lb.Height = 110; Canvas.SetLeft(lb, 120); Canvas.SetTop(lb, 200);
        var litems = new List<string>(); for (int k = 0; k < 8; k++) litems.Add(W());
        foreach (var it in litems) lb.Items.Add(it);
        lb.SelectionChanged += delegate { if (lb.SelectedItem != null) { kv["list"] = (string)lb.SelectedItem; Save("list", (string)lb.SelectedItem); } };
        cv.Children.Add(lb);
        man.Append(",\"list\":{\"label\":" + J(llab) + ",\"id\":" + J(lid) + ",\"items\":[");
        for (int k = 0; k < litems.Count; k++) { if (k > 0) man.Append(","); man.Append(J(litems[k])); }
        man.Append("]}");
        // Slider
        string slab = W(), sid = "sld_" + rng.Next(0x1000, 0xffff).ToString("x");
        var sl = new Slider(); Tag(sl, sid, slab); sl.Minimum = 0; sl.Maximum = 100; sl.Width = 260; Canvas.SetLeft(sl, 440); Canvas.SetTop(sl, 206);
        sl.ValueChanged += delegate { kv["slider"] = ((int)Math.Round(sl.Value)).ToString(); Save("slider", kv["slider"]); };
        cv.Children.Add(sl);
        man.Append(",\"slider\":{\"label\":" + J(slab) + ",\"id\":" + J(sid) + "}");
        // Status line
        status = new TextBlock(); status.Text = "ev=none;"; AutomationProperties.SetAutomationId(status, "status_line");
        status.Width = 700; Canvas.SetLeft(status, 12); Canvas.SetTop(status, 440);
        cv.Children.Add(status);
        man.Append(",\"status_id\":\"status_line\"}");
        File.WriteAllText(Path.Combine(dir, "manifest.json"), man.ToString(), new UTF8Encoding(false));
        lbRef = lb; cbRef = cb;
        win.ContentRendered += delegate { Save("ready", ""); };
        new Application().Run(win);
    }
}

static class NoAct {
    [System.Runtime.InteropServices.DllImport("user32.dll", EntryPoint="GetWindowLongW")] static extern int Get(IntPtr h, int i);
    [System.Runtime.InteropServices.DllImport("user32.dll", EntryPoint="SetWindowLongW")] static extern int Put(IntPtr h, int i, int v);
    public static void Set(IntPtr h) { Put(h, -20, Get(h, -20) | 0x08000000); }
}
