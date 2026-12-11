// Non-UIA fixture: ONE owner-drawn control paints all "buttons" (GDI+ text), no per-item accessibility.
// Oracle = state.json + events.jsonl written by the app on every click. Rects are written to the manifest
// under "oracle_rects" for scoring only; a runtime must find targets from pixels (OCR) and the UIA hit test.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Text;
using System.Windows.Forms;

class Canvas : Control
{
    public List<string> labels = new List<string>(); public List<Rectangle> rects = new List<Rectangle>();
    public List<bool> enabled = new List<bool>(); public List<bool> pressed = new List<bool>();
    public List<int> kind = new List<int>(); public int hover = -1; public bool anim = false; public string status = "Last: -"; public Rectangle statusRect;
    public Canvas() { DoubleBuffered = true; Font = new Font("Segoe UI", 11f); }
    protected override void OnPaint(PaintEventArgs e)
    {
        e.Graphics.Clear(Color.White);
        e.Graphics.TextRenderingHint = System.Drawing.Text.TextRenderingHint.ClearTypeGridFit;
        for (int i = 0; i < rects.Count; i++)
        {
            Color fill = !enabled[i] ? Color.Gainsboro : pressed[i] ? Color.SeaGreen : (kind[i] == 3 && anim) ? Color.Gold : (hover == i && kind[i] == 1) ? Color.LightSalmon : Color.AliceBlue;
            using (var b = new SolidBrush(fill)) e.Graphics.FillRectangle(b, rects[i]);
            e.Graphics.DrawRectangle(Pens.Black, rects[i]);
            var sf = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center };
            e.Graphics.DrawString(labels[i], Font, enabled[i] ? Brushes.Black : Brushes.Gray, rects[i], sf);
        }
        e.Graphics.DrawString(status, Font, Brushes.Black, statusRect, new StringFormat { LineAlignment = StringAlignment.Center });
    }
}

static class CanvasFixture
{
    static string dir; static int seed; static int seq = 0; static Dictionary<string,int> clicks = new Dictionary<string,int>();
    static string J(string s){ return "\"" + (s??"").Replace("\\","\\\\").Replace("\"","\\\"") + "\""; }
    static void Save(string ev, string detail)
    {
        seq++;
        var sb = new StringBuilder("{\"seed\":" + seed + ",\"seq\":" + seq + ",\"last_event\":" + J(ev) + ",\"last_detail\":" + J(detail) + ",\"pid\":" + System.Diagnostics.Process.GetCurrentProcess().Id + ",\"clicks\":{");
        bool f = true; foreach (var p in clicks) { if (!f) sb.Append(","); f = false; sb.Append(J(p.Key) + ":" + p.Value); }
        sb.Append("}}");
        var tmp = Path.Combine(dir, "state.json.tmp"); var fin = Path.Combine(dir, "state.json");
        File.WriteAllText(tmp, sb.ToString(), new UTF8Encoding(false)); if (File.Exists(fin)) File.Delete(fin); File.Move(tmp, fin);
        File.AppendAllText(Path.Combine(dir, "events.jsonl"), "{\"seq\":" + seq + ",\"unix_ms\":" + DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + ",\"event\":" + J(ev) + ",\"detail\":" + J(detail) + "}\n", new UTF8Encoding(false));
    }
    static string[] en = { "Alpha","Bravo","Cedar","Delta","Ember","Fjord","Garnet","Harbor","Indigo","Juniper","Lumen","Magnet","Nimbus","Quartz","Raven","Tundra","Vertex","Willow","Zephyr" };
    static string[] ru = { "Сохранить","Отмена","Принять","Удалить","Открыть","Закрыть","Начать","Отправить","Выбрать","Готово" };
    [STAThread]
    static void Main(string[] args)
    {
        dir = "."; seed = 1;
        for (int i = 0; i < args.Length - 1; i++) { if (args[i] == "--seed") seed = int.Parse(args[i+1]); if (args[i] == "--dir") dir = args[i+1]; }
        Directory.CreateDirectory(dir);
        var rng = new Random(seed);
        Application.EnableVisualStyles();
        var form = new NoActForm { Text = "CUACanvas-" + seed.ToString("x"), StartPosition = FormStartPosition.Manual, AutoScaleMode = AutoScaleMode.None };
        form.ClientSize = new Size(560, 390); form.Location = new Point(120 + rng.Next(0, 200), 100 + rng.Next(0, 80));
        var cv = new Canvas { Dock = DockStyle.Fill }; form.Controls.Add(cv);
        var used = new HashSet<string>();
        var order = new List<int>(); for (int i = 0; i < 12; i++) order.Add(i);
        for (int i = order.Count - 1; i > 0; i--) { int j = rng.Next(i + 1); int t = order[i]; order[i] = order[j]; order[j] = t; }
        // 9 slots (3x3): 4 English, 3 Russian, 1 disabled, 1 duplicate of the first English label
        int n = 8; var man = new StringBuilder("{\"seed\":" + seed + ",\"title\":" + J(form.Text) + ",\"buttons\":[");
        var rr = new StringBuilder();
        for (int k = 0; k < n; k++)
        {
            string lab; do { lab = (k < 4 ? en[rng.Next(en.Length)] + rng.Next(10, 99) : k < 7 ? ru[rng.Next(ru.Length)] + rng.Next(10, 99) : "Lock" + rng.Next(10, 99)); } while (!used.Add(lab));
            int slot = order[k];
            var r = new Rectangle(20 + (slot % 3) * 180, 20 + (slot / 3) * 80, 160, 60);
            cv.labels.Add(lab); cv.rects.Add(r); cv.enabled.Add(k != 7); cv.pressed.Add(false); cv.kind.Add(0);
            if (k > 0) { man.Append(","); rr.Append(","); }
            man.Append("{\"label\":" + J(lab) + ",\"enabled\":" + (k != 7 ? "true" : "false") + "}");
            rr.Append("{\"label\":" + J(lab) + ",\"x\":" + r.X + ",\"y\":" + r.Y + ",\"w\":" + r.Width + ",\"h\":" + r.Height + "}");
        }
        cv.statusRect = new Rectangle(20, 340, 520, 40);
        string[] tk = { "Hover", "Wrong", "Anim" }; var tr = new StringBuilder();
        for (int t = 0; t < 3; t++)
        {
            string lab; do { lab = tk[t] + rng.Next(10, 99); } while (!used.Add(lab));
            int slot = order[8 + t]; var r = new Rectangle(20 + (slot % 3) * 180, 20 + (slot / 3) * 80, 160, 60);
            cv.labels.Add(lab); cv.rects.Add(r); cv.enabled.Add(true); cv.pressed.Add(false); cv.kind.Add(t + 1);
            if (t > 0) tr.Append(","); tr.Append("{\"label\":" + J(lab) + ",\"kind\":" + J(tk[t]) + "}");
        }
        man.Append("],\"traps\":[" + tr + "],\"status_rect\":{\"x\":20,\"y\":340,\"w\":520,\"h\":40},\"oracle_rects\":[" + rr + "]}");
        var tm = new Timer { Interval = 80 }; tm.Tick += delegate { cv.anim = !cv.anim; cv.Invalidate(); }; tm.Start();
        cv.MouseMove += delegate(object s, MouseEventArgs e)
        {
            int h = -1; for (int i = 0; i < cv.rects.Count; i++) if (cv.rects[i].Contains(e.Location)) h = i;
            if (h != cv.hover) { cv.hover = h; cv.Invalidate(); }
        };
        cv.MouseDown += delegate(object s, MouseEventArgs e)
        {
            for (int i = 0; i < cv.rects.Count; i++) if (cv.rects[i].Contains(e.Location))
            {
                if (!cv.enabled[i]) { Save("click_disabled", cv.labels[i]); return; }
                if (cv.kind[i] == 1 || cv.kind[i] == 3) { cv.pressed[i] = false; Save("trap_click", cv.labels[i]); return; }
                cv.pressed[i] = !cv.pressed[i];
                if (cv.kind[i] == 2) { cv.status = "Last: " + cv.labels[0] + " #1"; cv.Invalidate(); Save("wrong_action", cv.labels[i]); return; }
                cv.Invalidate();
                int c; clicks.TryGetValue(cv.labels[i], out c); clicks[cv.labels[i]] = c + 1; cv.status = "Last: " + cv.labels[i] + " #" + (c + 1); cv.Invalidate(); Save("click", cv.labels[i]); return;
            }
            Save("click_miss", e.X + "," + e.Y);
        };
        File.WriteAllText(Path.Combine(dir, "manifest.json"), man.ToString(), new UTF8Encoding(false));
        Save("start", "");
        Application.Run(form);
    }
}

class NoActForm : Form {
    protected override bool ShowWithoutActivation { get { return true; } }
    protected override CreateParams CreateParams { get { var cp = base.CreateParams; if ((Environment.GetEnvironmentVariable("CUA_FIXTURE_NOACT") == "1" || Array.IndexOf(Environment.GetCommandLineArgs(), "--noact") >= 0)) cp.ExStyle |= 0x08000000; /* WS_EX_NOACTIVATE */ return cp; } }
}
