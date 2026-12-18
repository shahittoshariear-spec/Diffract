// Diffract self-contained installer (compiled with the .NET Framework csc.exe).
// The Diffract executable is embedded as a gzip resource ("diffract.exe.gz").
using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("Diffract Setup")]
[assembly: AssemblyProduct("Diffract")]
[assembly: AssemblyDescription("Diffract 0.1.1 installer")]
[assembly: AssemblyCompany("Diffract")]
[assembly: AssemblyVersion("0.1.1.0")]
[assembly: AssemblyFileVersion("0.1.1.0")]

static class Program
{
    const string AppName = "Diffract";
    const string AppVersion = "0.1.1";
    static readonly string DefaultDir = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        Path.Combine("Programs", "Diffract"));

    [STAThread]
    static int Main(string[] args)
    {
        bool silent = false, uninstall = false, noLaunch = false;
        foreach (string a in args)
        {
            if (a == "--silent" || a == "/S") silent = true;
            if (a == "--uninstall") uninstall = true;
            if (a == "--no-launch") noLaunch = true;
        }
        if (uninstall) return Uninstall(silent);
        if (silent)
        {
            try
            {
                Install(DefaultDir, true, true, true, !noLaunch);
                return 0;
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine("Install failed: " + ex.Message);
                return 1;
            }
        }
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.Run(new SetupForm());
        return 0;
    }

    public static void Install(string dir, bool desktop, bool startMenu, bool associations, bool launch)
    {
        Directory.CreateDirectory(dir);
        foreach (Process p in Process.GetProcessesByName("diffract"))
        {
            try { p.Kill(); p.WaitForExit(2000); } catch { }
        }
        string exePath = Path.Combine(dir, "diffract.exe");
        ExtractPayload(exePath);
        try
        {
            string self = Assembly.GetExecutingAssembly().Location;
            string uninst = Path.Combine(dir, "uninstall.exe");
            if (!string.Equals(self, uninst, StringComparison.OrdinalIgnoreCase))
                File.Copy(self, uninst, true);
        }
        catch { }
        if (desktop)
            CreateShortcut(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "Diffract.lnk"), exePath, dir);
        if (startMenu)
        {
            string sm = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "Diffract.lnk");
            try { Directory.CreateDirectory(Path.GetDirectoryName(sm)); } catch { }
            CreateShortcut(sm, exePath, dir);
        }
        if (associations)
        {
            try { RunHidden(exePath, "--register"); } catch { }
        }
        using (RegistryKey key = Registry.CurrentUser.CreateSubKey(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\Diffract"))
        {
            if (key != null)
            {
                key.SetValue("DisplayName", "Diffract");
                key.SetValue("DisplayVersion", AppVersion);
                key.SetValue("Publisher", "Diffract");
                key.SetValue("InstallLocation", dir);
                key.SetValue("DisplayIcon", exePath + ",0");
                key.SetValue("UninstallString", "\"" + Path.Combine(dir, "uninstall.exe") + "\" --uninstall");
                key.SetValue("NoModify", 1, RegistryValueKind.DWord);
                key.SetValue("NoRepair", 1, RegistryValueKind.DWord);
                key.SetValue("EstimatedSize", 16294, RegistryValueKind.DWord);
            }
        }
        if (launch)
        {
            try
            {
                Process.Start(new ProcessStartInfo(exePath) { WorkingDirectory = dir, UseShellExecute = true });
            }
            catch { }
        }
    }

    static void ExtractPayload(string dest)
    {
        Assembly asm = Assembly.GetExecutingAssembly();
        using (Stream res = asm.GetManifestResourceStream("diffract.exe.gz"))
        {
            if (res == null) throw new Exception("Embedded Diffract payload is missing.");
            string tmp = dest + ".new";
            using (GZipStream gz = new GZipStream(res, CompressionMode.Decompress))
            using (FileStream fs = new FileStream(tmp, FileMode.Create, FileAccess.Write, FileShare.None))
            {
                byte[] buf = new byte[65536];
                int n;
                while ((n = gz.Read(buf, 0, buf.Length)) > 0) fs.Write(buf, 0, n);
            }
            if (File.Exists(dest)) File.Delete(dest);
            File.Move(tmp, dest);
        }
    }

    static void CreateShortcut(string lnk, string target, string workDir)
    {
        try
        {
            Type shellType = Type.GetTypeFromProgID("WScript.Shell");
            if (shellType == null) return;
            object shell = Activator.CreateInstance(shellType);
            object sc = shellType.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnk });
            Type scType = sc.GetType();
            scType.InvokeMember("TargetPath", BindingFlags.SetProperty, null, sc, new object[] { target });
            scType.InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, sc, new object[] { workDir });
            scType.InvokeMember("Description", BindingFlags.SetProperty, null, sc, new object[] { "Diffract download manager" });
            scType.InvokeMember("IconLocation", BindingFlags.SetProperty, null, sc, new object[] { target + ",0" });
            scType.InvokeMember("Save", BindingFlags.InvokeMethod, null, sc, null);
        }
        catch { }
    }

    static void RunHidden(string exe, string args)
    {
        ProcessStartInfo psi = new ProcessStartInfo(exe, args);
        psi.UseShellExecute = false;
        psi.CreateNoWindow = true;
        psi.WindowStyle = ProcessWindowStyle.Hidden;
        using (Process p = Process.Start(psi))
        {
            if (p != null) p.WaitForExit(10000);
        }
    }

    static void SafeDelete(string path)
    {
        try { if (File.Exists(path)) File.Delete(path); } catch { }
    }

    static int Uninstall(bool silent)
    {
        string dir = DefaultDir;
        try
        {
            using (RegistryKey key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\Diffract"))
            {
                if (key != null)
                {
                    object v = key.GetValue("InstallLocation");
                    if (v != null && !String.IsNullOrEmpty(v.ToString())) dir = v.ToString();
                }
            }
        }
        catch { }
        foreach (Process p in Process.GetProcessesByName("diffract"))
        {
            try { p.Kill(); p.WaitForExit(2000); } catch { }
        }
        string exe = Path.Combine(dir, "diffract.exe");
        try { if (File.Exists(exe)) RunHidden(exe, "--unregister"); } catch { }
        SafeDelete(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "Diffract.lnk"));
        SafeDelete(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "Diffract.lnk"));
        try { Registry.CurrentUser.DeleteSubKeyTree(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\Diffract", false); } catch { }
        string self = Path.GetFullPath(Assembly.GetExecutingAssembly().Location);
        try
        {
            foreach (string f in Directory.GetFiles(dir))
            {
                if (!string.Equals(Path.GetFullPath(f), self, StringComparison.OrdinalIgnoreCase))
                    SafeDelete(f);
            }
        }
        catch { }
        try
        {
            ProcessStartInfo psi = new ProcessStartInfo("cmd.exe",
                "/c ping 127.0.0.1 -n 3 > nul & rmdir /s /q \"" + dir + "\"");
            psi.CreateNoWindow = true;
            psi.UseShellExecute = false;
            psi.WindowStyle = ProcessWindowStyle.Hidden;
            Process.Start(psi);
        }
        catch { }
        if (!silent)
            MessageBox.Show("Diffract was uninstalled.", "Diffract Setup", MessageBoxButtons.OK, MessageBoxIcon.Information);
        return 0;
    }
}

class SetupForm : Form
{
    TextBox pathBox;
    Button browseButton;
    Button installButton;
    Button cancelButton;
    CheckBox chkDesktop;
    CheckBox chkStart;
    CheckBox chkAssoc;
    CheckBox chkLaunch;
    Label statusLabel;

    public SetupForm()
    {
        Text = "Diffract 0.1.1 Setup";
        Font = new Font("Segoe UI", 9F);
        ClientSize = new Size(540, 350);
        StartPosition = FormStartPosition.CenterScreen;
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = false;
        MinimizeBox = false;
        BackColor = Color.FromArgb(248, 249, 252);

        Label title = new Label();
        title.Text = "Diffract 0.1.1 Setup";
        title.Font = new Font("Segoe UI", 17F, FontStyle.Bold);
        title.ForeColor = Color.FromArgb(15, 22, 36);
        title.AutoSize = true;
        title.Location = new Point(24, 20);
        Controls.Add(title);

        Label sub = new Label();
        sub.Text = "A fast, modern download manager for Windows.\nInstalls for the current user — no administrator rights required.";
        sub.ForeColor = Color.FromArgb(70, 82, 102);
        sub.AutoSize = true;
        sub.Location = new Point(26, 58);
        Controls.Add(sub);

        Label locLabel = new Label();
        locLabel.Text = "Install location";
        locLabel.AutoSize = true;
        locLabel.Location = new Point(26, 112);
        Controls.Add(locLabel);

        pathBox = new TextBox();
        pathBox.Location = new Point(26, 134);
        pathBox.Width = 400;
        pathBox.Text = Program_DefaultDir;
        Controls.Add(pathBox);

        browseButton = new Button();
        browseButton.Text = "Browse…";
        browseButton.Location = new Point(434, 132);
        browseButton.Width = 80;
        browseButton.Click += delegate
        {
            using (FolderBrowserDialog dlg = new FolderBrowserDialog())
            {
                dlg.Description = "Choose the Diffract install folder";
                dlg.SelectedPath = pathBox.Text;
                if (dlg.ShowDialog(this) == DialogResult.OK) pathBox.Text = dlg.SelectedPath;
            }
        };
        Controls.Add(browseButton);

        chkDesktop = MakeCheck("Create a Desktop shortcut", true, 176);
        chkStart = MakeCheck("Create a Start Menu shortcut", true, 200);
        chkAssoc = MakeCheck("Register magnet: and .torrent associations", true, 224);
        chkLaunch = MakeCheck("Launch Diffract after installing", true, 248);

        statusLabel = new Label();
        statusLabel.Text = "Ready to install.";
        statusLabel.ForeColor = Color.FromArgb(90, 102, 122);
        statusLabel.AutoSize = true;
        statusLabel.Location = new Point(26, 286);
        Controls.Add(statusLabel);

        installButton = new Button();
        installButton.Text = "Install";
        installButton.Location = new Point(332, 300);
        installButton.Size = new Size(88, 32);
        installButton.BackColor = Color.FromArgb(37, 99, 235);
        installButton.ForeColor = Color.White;
        installButton.FlatStyle = FlatStyle.Flat;
        installButton.FlatAppearance.BorderSize = 0;
        installButton.Font = new Font("Segoe UI", 9F, FontStyle.Bold);
        installButton.Click += OnInstall;
        Controls.Add(installButton);

        cancelButton = new Button();
        cancelButton.Text = "Cancel";
        cancelButton.Location = new Point(426, 300);
        cancelButton.Size = new Size(88, 32);
        cancelButton.DialogResult = DialogResult.Cancel;
        Controls.Add(cancelButton);

        AcceptButton = installButton;
        CancelButton = cancelButton;
    }

    static string Program_DefaultDir
    {
        get
        {
            return Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                Path.Combine("Programs", "Diffract"));
        }
    }

    CheckBox MakeCheck(string text, bool value, int y)
    {
        CheckBox cb = new CheckBox();
        cb.Text = text;
        cb.Checked = value;
        cb.AutoSize = true;
        cb.Location = new Point(26, y);
        Controls.Add(cb);
        return cb;
    }

    void OnInstall(object sender, EventArgs e)
    {
        string dir = pathBox.Text.Trim();
        if (dir.Length == 0)
        {
            MessageBox.Show(this, "Choose an install folder.", "Diffract Setup", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return;
        }
        installButton.Enabled = false;
        browseButton.Enabled = false;
        statusLabel.Text = "Installing…";
        Application.DoEvents();
        try
        {
            Program.Install(dir, chkDesktop.Checked, chkStart.Checked, chkAssoc.Checked, chkLaunch.Checked);
            statusLabel.Text = "Installed.";
            MessageBox.Show(this, "Diffract 0.1.1 has been installed to:\n" + dir,
                "Diffract Setup", MessageBoxButtons.OK, MessageBoxIcon.Information);
            Close();
        }
        catch (Exception ex)
        {
            statusLabel.Text = "Install failed.";
            MessageBox.Show(this, ex.Message, "Diffract Setup", MessageBoxButtons.OK, MessageBoxIcon.Error);
            installButton.Enabled = true;
            browseButton.Enabled = true;
        }
    }
}
