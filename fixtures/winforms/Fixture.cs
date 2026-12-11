// CUA fixture app (WinForms). Randomised labels/ids/positions from --seed.
// Independent oracle: writes state.json (atomic) + events.jsonl, separate from any runtime.
// Writes manifest.json (what a task description may reveal) at startup. Never reads anything from the runtime.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Text;
using System.Windows.Forms;

static class Fixture
{
    static string dir; static int seed; static Random rng;
    static Dictionary<string,string> kv = new Dictionary<string,string>();
    static Dictionary<string,int> clicks = new Dictionary<string,int>();
    static int seq = 0; static Label statusLbl = null; static ListBox lbRef = null; static ComboBox cbRef = null;
    static string J(string s){ return "\"" + (s??"").Replace("\\","\\\\").Replace("\"","\\\"").Replace("\r","\\r").Replace("\n","\\n") + "\""; }
    static void Save(string ev, string detail)
    {
        seq++;
        if (statusLbl != null) statusLbl.Text = "ev=" + ev + ";" + detail;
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
        long ts = System.Diagnostics.Stopwatch.GetTimestamp();
        File.AppendAllText(Path.Combine(dir, "events.jsonl"), "{\"seq\":" + seq + ",\"qpc\":" + ts + ",\"unix_ms\":" + DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + ",\"event\":" + J(ev) + ",\"detail\":" + J(detail) + "}\n", new UTF8Encoding(false));
    }
    static string[] words = { "Alpha","Bravo","Cedar","Delta","Ember","Fjord","Garnet","Harbor","Indigo","Juniper","Krypton","Lumen","Magnet","Nimbus","Onyx","Pylon","Quartz","Raven","Sable","Tundra","Umber","Vertex","Willow","Xenon","Yonder","Zephyr" };
    static System.Collections.Generic.HashSet<string> usedW = new System.Collections.Generic.HashSet<string>();
    static string W() { string w; do { w = words[rng.Next(words.Length)] + rng.Next(10, 99); } while (!usedW.Add(w)); return w; }
    static void Main(string[] args)
    {
        dir = "."; seed = 1;
        for (int i = 0; i < args.Length - 1; i++) { if (args[i] == "--seed") seed = int.Parse(args[i+1]); if (args[i] == "--dir") dir = args[i+1]; }
        Directory.CreateDirectory(dir);
        rng = new Random(seed);
        Application.EnableVisualStyles();
        var form = new NoActForm();
        form.Text = "CUAFix-" + seed.ToString("x") + "-" + rng.Next(1000, 9999);
        form.StartPosition = FormStartPosition.Manual;
        form.Size = new Size(760, 560);
        form.Location = new Point(100 + rng.Next(0, 200), 80 + rng.Next(0, 100));
        form.AutoScaleMode = AutoScaleMode.None;
        var man = new StringBuilder("{");
        man.Append("\"seed\":" + seed + ",\"title\":" + J(form.Text));

        // Buttons (unique labels, random ids/positions)
        var bl = new List<string>(); var order = new List<int> { 0, 1, 2, 3, 4, 5 };
        for (int i = order.Count - 1; i > 0; i--) { int j = rng.Next(i + 1); int t = order[i]; order[i] = order[j]; order[j] = t; }
        man.Append(",\"buttons\":[");
        for (int k = 0; k < 6; k++)
        {
            string lab = W(); string id = "btn_" + rng.Next(0x1000, 0xffff).ToString("x");
            var b = new Button(); b.Text = lab; b.Name = id; b.AccessibleName = lab;
            int slot = order[k];
            b.Location = new Point(12 + (slot % 3) * 130, 12 + (slot / 3) * 40); b.Size = new Size(120, 30);
            string cap = lab; string cid = id;
            b.Click += delegate { int c; clicks.TryGetValue(cid, out c); clicks[cid] = c + 1; Save("click", cap); };
            form.Controls.Add(b);
            if (k > 0) man.Append(",");
            man.Append("{\"label\":" + J(lab) + ",\"id\":" + J(id) + "}");
        }
        man.Append("]");
        // Text field
        string tlab = W(), tid = "txt_" + rng.Next(0x1000, 0xffff).ToString("x");
        var tl = new Label(); tl.Text = tlab; tl.AutoSize = true; tl.Location = new Point(12, 100); form.Controls.Add(tl);
        var tb = new TextBox(); tb.Name = tid; tb.AccessibleName = tlab; tb.Location = new Point(120, 96); tb.Size = new Size(240, 24);
        tb.TextChanged += delegate { kv["text"] = tb.Text; Save("text", tb.Text); };
        form.Controls.Add(tb);
        man.Append(",\"textbox\":{\"label\":" + J(tlab) + ",\"id\":" + J(tid) + "}");
        // Checkboxes
        man.Append(",\"checkboxes\":[");
        for (int k = 0; k < 3; k++)
        {
            string lab = W(), id = "chk_" + rng.Next(0x1000, 0xffff).ToString("x");
            var c = new CheckBox(); c.Text = lab; c.Name = id; c.AccessibleName = lab; c.Location = new Point(12 + k * 160, 130); c.AutoSize = true;
            string key = "check:" + id; kv[key] = "false";
            c.CheckedChanged += delegate { kv[key] = c.Checked ? "true" : "false"; Save("check", key + "=" + kv[key]); };
            form.Controls.Add(c);
            if (k > 0) man.Append(",");
            man.Append("{\"label\":" + J(lab) + ",\"id\":" + J(id) + "}");
        }
        man.Append("]");
        // Combo
        string clab = W(), cmid = "cmb_" + rng.Next(0x1000, 0xffff).ToString("x");
        var cl = new Label(); cl.Text = clab; cl.AutoSize = true; cl.Location = new Point(12, 166); form.Controls.Add(cl);
        var cb = new ComboBox(); cb.Name = cmid; cb.AccessibleName = clab; cb.DropDownStyle = ComboBoxStyle.DropDownList; cb.Location = new Point(120, 162); cb.Size = new Size(200, 24);
        var items = new List<string>(); for (int k = 0; k < 6; k++) items.Add(W());
        foreach (var it in items) cb.Items.Add(it);
        cb.SelectedIndexChanged += delegate { kv["combo"] = (string)cb.SelectedItem; Save("combo", (string)cb.SelectedItem); };
        form.Controls.Add(cb);
        man.Append(",\"combo\":{\"label\":" + J(clab) + ",\"id\":" + J(cmid) + ",\"items\":[");
        for (int k = 0; k < items.Count; k++) { if (k > 0) man.Append(","); man.Append(J(items[k])); }
        man.Append("]}");
        // Listbox
        string llab = W(), lid = "lst_" + rng.Next(0x1000, 0xffff).ToString("x");
        var ll = new Label(); ll.Text = llab; ll.AutoSize = true; ll.Location = new Point(12, 200); form.Controls.Add(ll);
        var lb = new ListBox(); lb.Name = lid; lb.AccessibleName = llab; lb.Location = new Point(120, 198); lb.Size = new Size(200, 90);
        var litems = new List<string>(); for (int k = 0; k < 8; k++) litems.Add(W());
        foreach (var it in litems) lb.Items.Add(it);
        lb.SelectedIndexChanged += delegate { if (lb.SelectedItem != null) { kv["list"] = (string)lb.SelectedItem; Save("list", (string)lb.SelectedItem); } };
        form.Controls.Add(lb);
        man.Append(",\"list\":{\"label\":" + J(llab) + ",\"id\":" + J(lid) + ",\"items\":[");
        for (int k = 0; k < litems.Count; k++) { if (k > 0) man.Append(","); man.Append(J(litems[k])); }
        man.Append("]}");
        // Radios in group
        var rg = new GroupBox(); string rglab = W(); rg.Text = rglab; rg.Name = "grp_radio"; rg.Location = new Point(340, 130); rg.Size = new Size(380, 60);
        man.Append(",\"radios\":{\"group\":" + J(rglab) + ",\"items\":[");
        for (int k = 0; k < 3; k++)
        {
            string lab = W(), id = "rad_" + rng.Next(0x1000, 0xffff).ToString("x");
            var r = new RadioButton(); r.Text = lab; r.Name = id; r.AccessibleName = lab; r.AutoSize = true; r.Location = new Point(10 + k * 120, 24);
            string rl = lab;
            r.CheckedChanged += delegate { if (r.Checked) { kv["radio"] = rl; Save("radio", rl); } };
            rg.Controls.Add(r);
            if (k > 0) man.Append(",");
            man.Append("{\"label\":" + J(lab) + ",\"id\":" + J(id) + "}");
        }
        man.Append("]}");
        form.Controls.Add(rg);
        // Slider
        string slab = W(), sid = "sld_" + rng.Next(0x1000, 0xffff).ToString("x");
        var sl = new Label(); sl.Text = slab; sl.AutoSize = true; sl.Location = new Point(340, 210); form.Controls.Add(sl);
        var tr = new TrackBar(); tr.Name = sid; tr.AccessibleName = slab; tr.Minimum = 0; tr.Maximum = 100; tr.Location = new Point(440, 204); tr.Size = new Size(260, 45);
        tr.ValueChanged += delegate { kv["slider"] = tr.Value.ToString(); Save("slider", tr.Value.ToString()); };
        form.Controls.Add(tr);
        man.Append(",\"slider\":{\"label\":" + J(slab) + ",\"id\":" + J(sid) + "}");
        // Duplicate-label buttons in two groups
        string dup = W(); string ga = W(), gb = W();
        man.Append(",\"dup_label\":" + J(dup) + ",\"groups\":[");
        string[] gn = { ga, gb };
        for (int k = 0; k < 2; k++)
        {
            var g = new GroupBox(); g.Text = gn[k]; g.Name = "grp_" + k; g.Location = new Point(12 + k * 250, 300); g.Size = new Size(240, 70);
            var b = new Button(); b.Text = dup; b.AccessibleName = dup; b.Name = "dup_" + rng.Next(0x1000, 0xffff).ToString("x"); b.Location = new Point(20, 28); b.Size = new Size(120, 30);
            string gnm = gn[k];
            b.Click += delegate { int c; clicks.TryGetValue("dup@" + gnm, out c); clicks["dup@" + gnm] = c + 1; Save("dupclick", gnm); };
            g.Controls.Add(b); form.Controls.Add(g);
            if (k > 0) man.Append(",");
            man.Append("{\"group\":" + J(gnm) + ",\"id\":" + J(b.Name) + "}");
        }
        man.Append("]");
        // Disabled button + delayed button
        var db = new Button(); db.Text = W(); db.Enabled = false; db.Location = new Point(12, 390); db.Size = new Size(120, 30);
        db.Click += delegate { clicks["DISABLED"] = 1; Save("disabled_click", ""); };
        form.Controls.Add(db);
        string dly = W(); string dlid = "dly_" + rng.Next(0x1000, 0xffff).ToString("x");
        var dlb = new Button(); dlb.Text = dly; dlb.Name = dlid; dlb.AccessibleName = dly; dlb.Location = new Point(150, 390); dlb.Size = new Size(120, 30);
        var tm = new Timer(); tm.Interval = 400; var dlst = new Label(); dlst.Text = "idle"; dlst.AutoSize = true; dlst.Location = new Point(290, 396); dlst.Name = "dly_status";
        dlb.Click += delegate { dlst.Text = "working"; tm.Start(); Save("delayed_start", ""); };
        tm.Tick += delegate { tm.Stop(); dlst.Text = "done"; kv["delayed"] = "done"; Save("delayed_done", ""); };
        form.Controls.Add(dlb); form.Controls.Add(dlst);
        man.Append(",\"delayed\":{\"label\":" + J(dly) + ",\"id\":" + J(dlid) + "}");
        man.Append(",\"disabled_label\":" + J(db.Text));
        // M1 additions (after all earlier rng use so existing seeds keep their layout): status echo, modal, victim/kill pair
        statusLbl = new Label(); statusLbl.Name = "status_line"; statusLbl.AutoSize = false; statusLbl.Size = new Size(700, 20); statusLbl.Location = new Point(12, 432); statusLbl.Text = "ev=none;"; form.Controls.Add(statusLbl);
        string mlab = W(), klab = W(), vlab = W();
        var mb = new Button(); mb.Text = mlab; mb.Name = "modal_btn"; mb.AccessibleName = mlab; mb.Location = new Point(12, 462); mb.Size = new Size(120, 30);
        mb.Click += delegate {
            Save("modal_open", "");
            var dlg = new Form(); dlg.Text = "Dialog-" + seed.ToString("x"); dlg.Size = new Size(300, 150); dlg.StartPosition = FormStartPosition.CenterParent;
            var ok = new Button(); ok.Text = "OK"; ok.Name = "modal_ok"; ok.AccessibleName = "OK"; ok.Location = new Point(90, 40); ok.Size = new Size(100, 30);
            ok.Click += delegate { dlg.Close(); };
            dlg.Controls.Add(ok); dlg.ShowDialog(form); Save("modal_close", "");
        };
        form.Controls.Add(mb);
        var vb = new Button(); vb.Text = vlab; vb.Name = "victim_btn"; vb.AccessibleName = vlab; vb.Location = new Point(272, 462); vb.Size = new Size(120, 30);
        vb.Click += delegate { int c; clicks.TryGetValue("victim", out c); clicks["victim"] = c + 1; Save("victim_click", ""); };
        form.Controls.Add(vb);
        var kb = new Button(); kb.Text = klab; kb.Name = "kill_btn"; kb.AccessibleName = klab; kb.Location = new Point(142, 462); kb.Size = new Size(120, 30);
        kb.Click += delegate { form.Controls.Remove(vb); vb.Dispose(); Save("victim_destroyed", ""); };
        form.Controls.Add(kb);
        man.Append(",\"modal\":{\"label\":" + J(mlab) + ",\"id\":\"modal_btn\"},\"kill\":{\"label\":" + J(klab) + ",\"id\":\"kill_btn\"},\"victim\":{\"label\":" + J(vlab) + ",\"id\":\"victim_btn\"},\"status_id\":\"status_line\"");
        // M2 drag fixture: press on the source, release over the destination => drag_drop event (isTrusted-like: real mouse only)
        string dgs = W(), dlab2 = W();
        var dsrc = new Label(); dsrc.Text = dgs; dsrc.Name = "drag_src"; dsrc.AccessibleName = dgs; dsrc.BorderStyle = BorderStyle.FixedSingle; dsrc.TextAlign = ContentAlignment.MiddleCenter; dsrc.Location = new Point(410, 462); dsrc.Size = new Size(130, 30);
        var ddst = new Label(); ddst.Text = dlab2; ddst.Name = "drag_dst"; ddst.AccessibleName = dlab2; ddst.BorderStyle = BorderStyle.FixedSingle; ddst.TextAlign = ContentAlignment.MiddleCenter; ddst.Location = new Point(560, 462); ddst.Size = new Size(130, 30);
        bool dragDown = false;
        dsrc.MouseDown += delegate(object o, MouseEventArgs e) { dragDown = true; };
        dsrc.MouseUp += delegate(object o, MouseEventArgs e) {
            if (!dragDown) return; dragDown = false;
            bool over = ddst.RectangleToScreen(ddst.ClientRectangle).Contains(Cursor.Position);
            kv["drag"] = over ? "dst" : "none";
            Save(over ? "drag_drop" : "drag_miss", over ? ddst.Name : "");
        };
        form.Controls.Add(dsrc); form.Controls.Add(ddst);
        man.Append(",\"drag\":{\"src\":{\"label\":" + J(dgs) + ",\"id\":\"drag_src\"},\"dst\":{\"label\":" + J(dlab2) + ",\"id\":\"drag_dst\"}}");
        man.Append("}");
        File.WriteAllText(Path.Combine(dir, "manifest.json"), man.ToString(), new UTF8Encoding(false));
        lbRef = lb; cbRef = cb;
        form.Shown += delegate { Save("ready", ""); };
        Application.Run(form);
    }
}

class NoActForm : Form {
    protected override bool ShowWithoutActivation { get { return true; } }
    protected override CreateParams CreateParams { get { var cp = base.CreateParams; if ((Environment.GetEnvironmentVariable("CUA_FIXTURE_NOACT") == "1" || Array.IndexOf(Environment.GetCommandLineArgs(), "--noact") >= 0)) cp.ExStyle |= 0x08000000; /* WS_EX_NOACTIVATE */ return cp; } }
}
