// Current-user transaction coordinator embedded by agent.nsi. Built for .NET Framework 4.
// The installer and uninstaller both run it out of NSIS's private extraction directory.
using System;
using System.IO;
using System.Text;
using System.Collections.Generic;
using System.Security.Cryptography;
using System.Web.Script.Serialization;
using System.Threading;
using Microsoft.Win32;

sealed class Lifecycle
{
    const string Identity = "dev.agentharness.universal";
    const string Product = "Agent Harness Desktop";
    const string Startup = "AgentHarnessDesktop";
    static readonly string Temp = AppDomain.CurrentDomain.BaseDirectory;
    static readonly JavaScriptSerializer Json = new JavaScriptSerializer { MaxJsonLength = 65536 };
    static readonly string[] Names = {
        "InstallLocation", "DisplayName", "DisplayIcon", "DisplayVersion", "UninstallString",
        "Package", "NoModify", "NoRepair", Startup
    };
    string root, store, appKey, runKey;
    // No paths from the transaction file are ever used as destinations.
    string[] files;
    const int Image = 0, Remove = 1, Menu = 2, Desktop = 3, OldImage = 4, OldRemove = 5, Record = 6;
    const int License = 7, Notices = 8, OldLicense = 9, OldNotices = 10;
    string Pending { get { return Path.Combine(store, "pending.json"); } }
    string Tray { get { return "\"" + files[Image] + "\" --tray"; } }

    public sealed class Build
    {
        public string Version, Hash, Uninstall, LicenseHash, NoticesHash;
        // A signed in-place update replaces only the image. Preserve the
        // exact setup identity which owns its matching uninstaller.
        public string BaseHash, BaseVersion, Proof;
        public bool OwnsSetup() {
            return (BaseHash ?? Hash) == Config.Hash && (BaseVersion ?? Version) == Config.Version &&
                LicenseHash == Config.LicenseHash && NoticesHash == Config.NoticesHash;
        }
    }
    static Build SetupBuild(string removalHash)
    {
        return new Build { Version = Config.Version, Hash = Config.Hash, Uninstall = removalHash,
            LicenseHash = Config.LicenseHash, NoticesHash = Config.NoticesHash };
    }
    public sealed class Receipt
    {
        public string Owner, MenuHash, DesktopHash;
        public Build Current, Previous;
    }
    public sealed class Journal
    {
        public string Owner, Id;
        public string[] Before, After, Settings, Proposed;
    }
    static void Require(bool ok, string message)
    {
        if (!ok) throw new InvalidOperationException(message);
    }
    static bool Equal(string a, string b)
    {
        return string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
    }
    static string Folder(Environment.SpecialFolder folder)
    {
        string path = Environment.GetFolderPath(folder, Environment.SpecialFolderOption.DoNotVerify);
        Require(!string.IsNullOrWhiteSpace(path) && Path.IsPathRooted(path), "Windows did not report a user folder.");
        return path;
    }
    Lifecycle()
    {
        string programs, desktop, menu;
#if FIXTURE
        Require(Environment.GetEnvironmentVariable("AGENT_SETUP_FIXTURE") == Config.Id &&
            File.ReadAllText(Path.Combine(Config.Root, "fixture.id")) == Config.Id, "Missing test authorization.");
        programs = Path.Combine(Config.Root, "Programs");
        desktop = Path.Combine(Config.Root, "Desktop");
        menu = Path.Combine(Config.Root, "Menu");
        appKey = @"Software\AgentHarnessTests." + Config.Id + @"\Uninstall";
        runKey = @"Software\AgentHarnessTests." + Config.Id + @"\Run";
#else
        // A fixture configuration cannot compile this path even if its build flag is lost.
        Require(Config.ProductId == Identity, "Unexpected package identity.");
        programs = Path.Combine(Folder(Environment.SpecialFolder.LocalApplicationData), "Programs");
        desktop = Folder(Environment.SpecialFolder.DesktopDirectory);
        menu = Folder(Environment.SpecialFolder.Programs);
        appKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\" + Identity;
        runKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
#endif
        root = Path.Combine(programs, Product);
        store = Path.Combine(root, ".setup");
        files = new [] {
            Path.Combine(root, Product + ".exe"), Path.Combine(root, "Uninstall.exe"),
            Path.Combine(menu, Product + ".lnk"), Path.Combine(desktop, Product + ".lnk"),
            Path.Combine(store, "previous.image"), Path.Combine(store, "previous.remove"),
            Path.Combine(store, "receipt.json"),
            Path.Combine(root, "LICENSE"), Path.Combine(root, "THIRD-PARTY-NOTICES.txt"),
            Path.Combine(store, "previous.license"), Path.Combine(store, "previous.notices")
        };
        Require(!root.StartsWith(@"\\") && new DriveInfo(Path.GetPathRoot(root)).DriveType == DriveType.Fixed,
            "Use a local fixed drive for the installation.");
        foreach (string file in files) Check(file);
        Check(Pending);
    }
    static void Check(string path)
    {
        string leaf = Path.GetFullPath(path);
        for (string p = leaf; p != null; p = Path.GetDirectoryName(p))
        {
            try {
                var flags = File.GetAttributes(p);
                Require((flags & FileAttributes.ReparsePoint) == 0, "A redirected folder or link blocks setup.");
                Require(((flags & FileAttributes.Directory) == 0) == Equal(leaf, p), "Unexpected file or directory in the setup path.");
            }
            catch (FileNotFoundException) { }
            catch (DirectoryNotFoundException) { }
        }
    }
    static string Hash(string path)
    {
        Check(path);
        if (!File.Exists(path)) return null;
        using (var file = File.OpenRead(path))
        using (var sha = SHA256.Create())
            return BitConverter.ToString(sha.ComputeHash(file)).Replace("-", "");
    }
    static T Read<T>(string file)
    {
        Check(file);
        Require(new FileInfo(file).Length <= 65536, "Oversized setup record. Preserve this folder for inspection.");
        return Json.Deserialize<T>(File.ReadAllText(file));
    }
    static void Write(string file, object value)
    {
        Check(file);
        using (var output = new FileStream(file, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
            byte[] data = Encoding.UTF8.GetBytes(Json.Serialize(value));
            output.Write(data, 0, data.Length);
            output.Flush(true);
        }
    }
    static void Copy(string from, string to, string digest)
    {
        Check(from);
        Check(to);
        using (var source = File.OpenRead(from))
        using (var output = new FileStream(to, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
            source.CopyTo(output);
            output.Flush(true);
        }
        Require(digest != null && Hash(to) == digest, "A staged file failed verification.");
    }
    static void RemoveEmpty(string path)
    {
        try { if (Directory.Exists(path)) Directory.Delete(path, false); }
        catch (IOException) { } // An unrelated file or a concurrent setup still owns the folder.
        catch (UnauthorizedAccessException) { }
    }
    string Value(int i)
    {
        using (var key = Registry.CurrentUser.OpenSubKey(Names[i] == Startup ? runKey : appKey)) {
            if (key == null) return null;
            object v = key.GetValue(Names[i], null, RegistryValueOptions.DoNotExpandEnvironmentNames);
            if (v == null) return null;
            Require(key.GetValueKind(Names[i]) == (i == 6 || i == 7 ? RegistryValueKind.DWord : RegistryValueKind.String),
                "A registration value belongs to a different application.");
            return v.ToString();
        }
    }
    void Register(int i, string expected, string next)
    {
        string previous = Value(i);
        if (previous == next) return;
        if (Names[i] == Startup && next != null)
            Require(Equal(next, Tray) || Equal(next, "\"" + files[Image] + "\""), "Invalid sign-in recovery data.");
        Require(previous == expected, "Registration changed during setup. Existing settings were preserved.");
        string path = Names[i] == Startup ? runKey : appKey;
        using (var key = Registry.CurrentUser.CreateSubKey(path)) {
            if (next == null) key.DeleteValue(Names[i], false);
            else if (i == 6 || i == 7) key.SetValue(Names[i], int.Parse(next), RegistryValueKind.DWord);
            else key.SetValue(Names[i], next, RegistryValueKind.String);
            key.Flush();
        }
    }
    void EmptyRegistration()
    {
        using (var key = Registry.CurrentUser.OpenSubKey(appKey))
            if (key == null || key.ValueCount != 0 || key.SubKeyCount != 0) return;
        Registry.CurrentUser.DeleteSubKey(appKey, false);
    }
    static void Checkpoint(string name)
    {
#if FIXTURE
        if (Environment.GetEnvironmentVariable("AGENT_SETUP_INTERRUPT") == name) {
            TestResult(77);
            Environment.Exit(77);
        }
#endif
    }
#if FIXTURE
    // NSIS can return from its uninstall bootstrap before this helper exits.
    static void TestResult(int code)
    {
        if (Environment.GetEnvironmentVariable("AGENT_SETUP_FIXTURE") != Config.Id) return;
        var marker = Path.Combine(Config.Root, "fixture-result.txt");
        Check(marker);
        Check(marker + ".new");
        File.WriteAllText(marker + ".new", code.ToString());
        File.Move(marker + ".new", marker);
    }
#endif
    sealed class Ticket
    {
        public string id {get;set;}
        public string profile {get;set;}
        public string launcher {get;set;}
        public string phase {get;set;}
        public string original {get;set;}
        public string target {get;set;}
        public string from {get;set;}
        public string to {get;set;}
        public uint from_series {get;set;}
        public uint to_series {get;set;}
        public string rollback {get;set;}
        public string channel {get;set;}
        public int schema {get;set;}
        public int protocol {get;set;}
        public long at {get;set;}
    }
    static string Profile()
    {
#if FIXTURE
        return Path.Combine(Config.Root, "workspace-v1");
#else
        return Path.Combine(Folder(Environment.SpecialFolder.LocalApplicationData), Identity, "workspace-v1");
#endif
    }
    static string Updates { get { return Path.Combine(Profile(), "Updates"); } }
    static bool ExactPath(string recorded, string expected)
    {
        if (string.IsNullOrEmpty(recorded)) return false;
        if (recorded.StartsWith(@"\\?\")) recorded = recorded.Substring(4);
        return Equal(recorded, expected);
    }
    static byte[] Bounded(string path, int limit)
    {
        Check(path);
        using (var stream = File.OpenRead(path)) {
            Require(stream.Length > 0 && stream.Length <= limit, "Unexpected update receipt size.");
            using (var reader = new BinaryReader(stream)) return reader.ReadBytes((int)stream.Length);
        }
    }
    static string Unprotect(string path, int limit)
    {
        return new UTF8Encoding(false, true).GetString(
            ProtectedData.Unprotect(Bounded(path, limit), null, DataProtectionScope.CurrentUser));
    }
    Ticket ReadTicket(string id)
    {
        Guid guid;
        Require(Guid.TryParseExact(id, "D", out guid) && guid.ToString("D") == id,
            "Invalid update receipt identifier.");
        string record = Path.Combine(Updates, id, "ticket.state");
        var ticket = Json.Deserialize<Ticket>(Unprotect(record, 1048576));
        Require(ticket.id == id && ticket.schema == 1 && ticket.protocol == 1 &&
            ExactPath(ticket.profile, Profile()) && ExactPath(ticket.launcher, files[Image]),
            "The update receipt belongs to a different installation.");
        Require(ticket.from_series == 1 && ticket.to_series == 1,
            "Use the installer approved for this release series.");
        return ticket;
    }
    Ticket Active()
    {
        string pointer = Path.Combine(Updates, "current.state");
        Check(pointer);
        if (!File.Exists(pointer)) return null;
        Ticket ticket = ReadTicket(Unprotect(pointer, 16384));
        Require(ticket.phase == "Healthy" || ticket.phase == "Recovered",
            "Finish update recovery before changing the installation.");
        return ticket;
    }
    // DPAPI protects journal provenance but cannot replace release signing.
    // No executable or folder path is taken from that journal. Only the
    // helper pinned in this setup can verify the retained signed catalog.
    void VerifyCatalog(Ticket ticket, string digest, string path)
    {
        Require(ticket.phase == "Healthy" && ticket.rollback == null && Equal(ticket.target, digest) &&
            (ticket.channel == null || ticket.channel == "stable" || ticket.channel == "experimental"),
            "No completed update matches this file.");
        string verifier = Path.Combine(Temp, "Verify.exe");
        byte[] catalog = Bounded(Path.Combine(Updates, ticket.id, "catalog.json"), 1048576);
        Check(verifier);
        using (File.OpenRead(verifier)) {
            Require(Config.Pin.Length == 44 && Hash(verifier) == Config.VerifierHash,
                "Setup cannot verify this update.");
            var info = new System.Diagnostics.ProcessStartInfo(verifier) {
                WorkingDirectory = Temp, UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true
            };
            using (var proc = System.Diagnostics.Process.Start(info)) {
                string text = string.Join("\n", new string[] {
                    Config.Pin, digest, new FileInfo(path).Length.ToString(), ticket.to,
                    ticket.channel ?? "stable", ticket.at.ToString(), Convert.ToBase64String(catalog)
                });
                using (var stdin = proc.StandardInput.BaseStream) {
                    byte[] bytes = Encoding.ASCII.GetBytes(text);
                    stdin.Write(bytes, 0, bytes.Length);
                }
                if (!proc.WaitForExit(15000)) { proc.Kill(); throw new InvalidOperationException("Receipt verification timed out."); }
                Require(proc.ExitCode == 0, "The signed update receipt does not authorize this image.");
            }
        }
    }
    Build SignedImage(Build setup, string digest, string path, Ticket active)
    {
        Require(digest != null && Config.Pin.Length == 44 && active != null &&
            Equal(active.phase == "Recovered" ? active.original : active.target, digest),
            "The launcher was replaced outside a verified update. Your copy was preserved.");
        Ticket proof = active;
        if (active.phase == "Recovered" || active.rollback != null) {
            // A failed update or rollback may restore an earlier signed release.
            proof = null;
            foreach (string folder in Directory.EnumerateDirectories(Updates)) {
                string id = Path.GetFileName(folder);
                Guid guid;
                if (!Guid.TryParseExact(id, "D", out guid) || !File.Exists(Path.Combine(folder, "ticket.state"))) continue;
                var prior = ReadTicket(id);
                if (prior.phase == "Healthy" && prior.rollback == null && Equal(prior.target, digest)) { proof = prior; break; }
            }
            Require(proof != null, "The restored release has no previous healthy update receipt.");
        }
        VerifyCatalog(proof, digest, path);
        string baseVersion = setup.BaseVersion ?? setup.Version;
        Require(SetupVersions.SameSeriesReceipt(proof.from_series, proof.to_series, baseVersion, proof.from, proof.to),
            "Expected a newer signed version in this release series.");
        return new Build { Hash = digest, Version = proof.to, Uninstall = setup.Uninstall,
            LicenseHash = setup.LicenseHash, NoticesHash = setup.NoticesHash,
            BaseHash = setup.BaseHash ?? setup.Hash, BaseVersion = baseVersion, Proof = proof.id };
    }
    void Recheck(Build build, string path)
    {
        if (build.BaseHash == null) return;
        var proof = ReadTicket(build.Proof);
        Require(proof.to == build.Version &&
            SetupVersions.SameSeriesReceipt(proof.from_series, proof.to_series, build.BaseVersion, proof.from, proof.to),
            "An update receipt has changed since the previous setup.");
        VerifyCatalog(proof, build.Hash, path);
    }
    IDisposable HoldMaintenance()
    {
        if (Config.Pin.Length == 0) return null;
        string file = Path.Combine(Updates, "maintenance.lock");
        Check(file);
        return File.Exists(file) ? File.Open(file, FileMode.Open, FileAccess.Read, FileShare.None) : null;
    }
    string Backup(Journal tx, int i) { return Path.Combine(store, tx.Id + "." + i + ".bak"); }
    // The temporary NSIS copy can start before Windows releases the installed
    // bootstrap image. Retry only this removal and never reuse a stale hash.
    void DeleteUninstaller(string expected)
    {
        string path = files[Remove];
        var wait = System.Diagnostics.Stopwatch.StartNew();
        for (;;) {
            Require(expected != null && Hash(path) == expected,
                "The uninstaller changed during removal. Your copy was preserved.");
            try {
                File.Delete(path);
                return;
            } catch (UnauthorizedAccessException e) {
                if ((e.HResult & 0xffff) != 5 || wait.ElapsedMilliseconds >= 8000) throw;
            } catch (IOException e) {
                int code = e.HResult & 0xffff;
                if ((code != 32 && code != 33) || wait.ElapsedMilliseconds >= 8000) throw;
            }
#if FIXTURE
            if (Environment.GetEnvironmentVariable("AGENT_SETUP_INTERRUPT") == "registration") {
                string marker = Path.Combine(Config.Root, "fixture-uninstall-wait.txt");
                Check(marker);
                if (!File.Exists(marker)) File.WriteAllText(marker, "waiting");
            }
#endif
            Thread.Sleep(100);
        }
    }
    void Change(Journal tx, int i, string source, string expected, string next)
    {
        string target = files[i];
        string original = Hash(target);
        if (original == next) return;
        Require(original == expected, "A file changed outside setup. Your copy was preserved.");
        if (next == null) {
            if (i == Remove) DeleteUninstaller(expected);
            else File.Delete(target);
            return;
        }
        Directory.CreateDirectory(Path.GetDirectoryName(target));
        string stage = target + "." + tx.Id + ".new";
        Copy(source, stage, next);
        Require(Hash(target) == original, "A file changed during setup.");
        if (original == null) File.Move(stage, target);
        else File.Replace(stage, target, null);
        Require(Hash(target) == next, "Installed file verification failed.");
    }
    void Clean(Journal tx)
    {
        for (int i = 0; i < files.Length; i++) {
            string bak = Backup(tx, i);
            string stage = files[i] + "." + tx.Id + ".new";
            try {
                if (tx.Before[i] != null && Hash(bak) == tx.Before[i]) File.Delete(bak);
                if (tx.After[i] != null && Hash(stage) == tx.After[i]) File.Delete(stage);
            } catch (IOException) { } catch (UnauthorizedAccessException) { }
        }
        RemoveEmpty(store);
        RemoveEmpty(root);
    }
    void Recover()
    {
        if (Hash(Pending) == null) return;
        var tx = Read<Journal>(Pending);
        Guid id;
        Require(tx.Owner == Identity && Guid.TryParseExact(tx.Id, "N", out id) &&
            tx.Before.Length == files.Length && tx.After.Length == files.Length &&
            tx.Settings.Length == Names.Length && tx.Proposed.Length == Names.Length,
            "Setup recovery information is incomplete.");
        for (int i = 0; i < files.Length; i++)
            if (tx.Before[i] != tx.After[i] && tx.Before[i] != null && Hash(files[i]) != tx.Before[i])
                Require(Hash(Backup(tx, i)) == tx.Before[i], "The recovery copy changed. Keep the installation folder.");
        for (int i = files.Length - 1; i >= 0; --i)
            if (tx.Before[i] != tx.After[i]) Change(tx, i, Backup(tx, i), tx.After[i], tx.Before[i]);
        for (int i = 0; i < Names.Length; i++)
            if (tx.Settings[i] != tx.Proposed[i]) Register(i, tx.Proposed[i], tx.Settings[i]);
        EmptyRegistration();
        File.Delete(Pending);
        Clean(tx);
    }
    void Apply(Journal tx, string[] source)
    {
        Directory.CreateDirectory(store);
        try {
            for (int i = 0; i < files.Length; ++i)
                if (tx.Before[i] != tx.After[i] && tx.Before[i] != null)
                    Copy(files[i], Backup(tx, i), tx.Before[i]);
            string journal = Path.Combine(store, tx.Id + ".json");
            Write(journal, tx);
            File.Move(journal, Pending);
            Checkpoint("journal");
            for (int i = 0; i < files.Length; ++i) {
                if (tx.Before[i] != tx.After[i]) Change(tx, i, source[i], tx.Before[i], tx.After[i]);
                if (i == Image) Checkpoint("image");
                if (i == Desktop) Checkpoint("shortcuts");
            }
            for (int i = 0; i < Names.Length; i++)
                if (tx.Settings[i] != tx.Proposed[i]) Register(i, tx.Settings[i], tx.Proposed[i]);
            Checkpoint("registration");
            for (int i = 0; i < files.Length; i++)
                Require(Hash(files[i]) == tx.After[i], "Files changed during setup.");
            for (int i = 0; i < Names.Length; i++)
                Require(Value(i) == tx.Proposed[i], "Registration changed during setup.");
            EmptyRegistration();
            File.Delete(Pending);
        } catch {
            if (File.Exists(Pending)) Recover();
            else Clean(tx);
            throw;
        }
        Clean(tx);
    }
    string Shortcut(int i)
    {
        string link = Path.Combine(Temp, "Link" + i + ".lnk");
        Check(link);
        Require(!File.Exists(link), "Shortcut staging collision.");
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell", true));
        dynamic shortcut = shell.CreateShortcut(link);
        shortcut.TargetPath = files[Image];
        shortcut.WorkingDirectory = root;
        shortcut.Description = Product;
        shortcut.IconLocation = files[Image] + ",0";
        shortcut.Save();
        Require(Equal((string)shell.CreateShortcut(link).TargetPath, files[Image]), "Shortcut verification failed.");
        return link;
    }
    void Run(string[] args)
    {
        using (HoldMaintenance()) RunLocked(args);
    }
    void RunLocked(string[] args)
    {
        bool remove = args[0] == "remove", rollback = args[0] == "rollback";
        Require(!remove || Equal(args[1], root), "Run the registered uninstaller from its installed location.");
        Require(remove || rollback || args[0] == "install" || args[0] == "recover", "Unknown installation operation.");
        Recover();
        if (args[0] == "recover") return;
        var tx = new Journal {
            Owner = Identity, Id = Guid.NewGuid().ToString("N"),
            Before = Array.ConvertAll(files, Hash), Settings = new string[Names.Length]
        };
        for (int i = 0; i < Names.Length; ++i) tx.Settings[i] = Value(i);
        var source = (string[])files.Clone();
        var before = tx.Before;
        bool fresh = before[Record] == null;
        Receipt r = fresh ? new Receipt { Owner = Identity } : Read<Receipt>(files[Record]);
        string[] settings = tx.Settings;
        bool ownedStartup = Equal(settings[8], Tray) || Equal(settings[8], "\"" + files[Image] + "\"");
        Require(remove || settings[8] == null || (!fresh && ownedStartup),
            "Another launcher owns the sign-in entry. Disable it there first.");
        Require((settings[0] == null || Equal(settings[0], root)) &&
            (settings[4] == null || Equal(settings[4], "\"" + files[Remove] + "\"")),
            "A different installation owns this registration.");
        if (fresh) {
            Require(!remove && !rollback, "There is no matching installation.");
            using (var key = Registry.CurrentUser.OpenSubKey(appKey))
                Require(key == null, "Registration already exists. Preserve it and inspect the existing installation.");
            if (Directory.Exists(root))
                foreach (string p in Directory.GetFileSystemEntries(root))
                    Require(Equal(p, store) && Directory.Exists(store), "The install folder is already in use.");
            Require(before[Menu] == null && before[Desktop] == null && before[OldImage] == null &&
                before[OldRemove] == null && before[OldLicense] == null && before[OldNotices] == null,
                "A file or shortcut already exists. Keep or rename it before installing.");
        } else {
            Require(r.Owner == Identity && r.Current != null && (settings[5] == null || settings[5] == r.Current.Hash),
                "The setup receipt and registered installation disagree.");
            Require(before[Remove] == null || before[Remove] == r.Current.Uninstall,
                "The launcher or uninstaller was replaced outside setup. The existing copy was preserved.");
            Require(remove || ((before[License] == null || before[License] == r.Current.LicenseHash) &&
                (before[Notices] == null || before[Notices] == r.Current.NoticesHash)),
                "License files changed outside setup. Keep a copy before repairing this installation.");
            Ticket active = Config.Pin.Length == 0 ? null : Active();
            if (before[Image] != null && before[Image] == r.Current.Hash) Recheck(r.Current, files[Image]);
            if (before[Image] != null && before[Image] != r.Current.Hash) {
                if (before[Image] == r.Current.BaseHash) {
                    Require(active != null && active.phase == "Healthy" && active.rollback != null &&
                        Equal(active.target, before[Image]), "Unexpected replacement of the updated launcher.");
                    r.Current = new Build { Hash = r.Current.BaseHash, Version = r.Current.BaseVersion, Uninstall = r.Current.Uninstall,
                        LicenseHash = r.Current.LicenseHash, NoticesHash = r.Current.NoticesHash };
                } else r.Current = SignedImage(r.Current, before[Image], files[Image], active);
            }
            Require((before[OldImage] == null || (r.Previous != null && before[OldImage] == r.Previous.Hash)) &&
                (before[OldRemove] == null || (r.Previous != null && before[OldRemove] == r.Previous.Uninstall)) &&
                (before[OldLicense] == null || (r.Previous != null && before[OldLicense] == r.Previous.LicenseHash)) &&
                (before[OldNotices] == null || (r.Previous != null && before[OldNotices] == r.Previous.NoticesHash)),
                "A rollback copy was changed. Preserve it for inspection.");
            if (before[Image] != null)
                using (File.Open(files[Image], FileMode.Open, FileAccess.Read, FileShare.None)) { }
            if (remove || rollback)
                Require(r.Current.OwnsSetup(),
                    "Use the setup package or uninstaller for the installed version.");
        }
        string[] desired;
        if (remove) {
            source[Image] = source[Remove] = source[OldImage] = source[OldRemove] = source[Record] = null;
            source[OldLicense] = source[OldNotices] = null;
            if (r.Current.LicenseHash == before[License]) source[License] = null;
            if (r.Current.NoticesHash == before[Notices]) source[Notices] = null;
            if (r.MenuHash == before[Menu]) source[Menu] = null;
            if (r.DesktopHash == before[Desktop]) source[Desktop] = null;
            desired = new string[Names.Length];
            if (!ownedStartup) desired[8] = settings[8];
        } else {
            source[License] = Path.Combine(Temp, "LICENSE");
            source[Notices] = Path.Combine(Temp, "THIRD-PARTY-NOTICES.txt");
            if (rollback && r.Current.BaseHash != null) {
                source[Image] = Path.Combine(Temp, "Image.bin");
                source[Remove] = Path.Combine(Temp, "Remove.bin");
                Require(Hash(source[Image]) == Config.Hash && Hash(source[Remove]) != null,
                    "The original setup payload is unavailable.");
                r.Current = SetupBuild(Hash(source[Remove]));
            } else if (rollback) {
                Require(r.Previous != null && before[OldImage] != null && before[OldRemove] != null &&
                    before[OldLicense] != null && before[OldNotices] != null,
                    "No intact earlier version is available.");
                Recheck(r.Previous, files[OldImage]);
                source[Image] = files[OldImage];
                source[Remove] = files[OldRemove];
                source[License] = files[OldLicense];
                source[Notices] = files[OldNotices];
                source[OldImage] = source[OldRemove] = source[OldLicense] = source[OldNotices] = null;
                r.Current = r.Previous;
                r.Previous = null;
            } else {
                source[Image] = Path.Combine(Temp, "Image.bin");
                source[Remove] = Path.Combine(Temp, "Remove.bin");
                Require(Hash(source[Image]) == Config.Hash, "The image checksum failed. Obtain a fresh package.");
                var package = SetupBuild(Hash(source[Remove]));
                Require(package.Uninstall != null, "The uninstaller is missing.");
                if (!fresh && r.Current.BaseHash != null && r.Current.OwnsSetup()) {
                    Require(before[Image] == r.Current.Hash,
                        "Use the setup matching the signed image to restore a missing updated launcher.");
                    // Repair with the original installer must not downgrade a healthy update.
                    source[Image] = files[Image];
                    r.Current.Uninstall = package.Uninstall;
                    package = r.Current;
                } else if (!fresh) {
                    int order = SetupVersions.Compare(1, package.Version, 1, r.Current.Version);
                    Require(order > 0 || (order == 0 && package.Hash == r.Current.Hash &&
                        package.LicenseHash == r.Current.LicenseHash && package.NoticesHash == r.Current.NoticesHash),
                        "Setup refuses an older or conflicting build. Use the current setup for repair or rollback.");
                    if (order > 0) {
                        Require(before[Image] != null && before[Remove] != null &&
                            before[License] != null && before[Notices] != null,
                            "Repair this version before upgrading so rollback is available.");
                        // Copy a verified snapshot before replacing either live file.
                        source[OldImage] = Path.Combine(Temp, "Earlier.img");
                        source[OldRemove] = Path.Combine(Temp, "Earlier.un");
                        Copy(files[Image], source[OldImage], r.Current.Hash);
                        Copy(files[Remove], source[OldRemove], r.Current.Uninstall);
                        source[OldLicense] = Path.Combine(Temp, "Earlier.license");
                        source[OldNotices] = Path.Combine(Temp, "Earlier.notices");
                        Copy(files[License], source[OldLicense], r.Current.LicenseHash);
                        Copy(files[Notices], source[OldNotices], r.Current.NoticesHash);
                        r.Previous = r.Current;
                    }
                }
                r.Current = package;
            }
            if (before[Menu] == null) r.MenuHash = Hash(source[Menu] = Shortcut(Menu));
            if (before[Desktop] == null && (args[2] == "yes" || r.DesktopHash != null))
                r.DesktopHash = Hash(source[Desktop] = Shortcut(Desktop));
            source[Record] = Path.Combine(Temp, "NewReceipt.json");
            Write(source[Record], r);
            desired = new [] {
                root, Product, files[Image], r.Current.Version, "\"" + files[Remove] + "\"",
                r.Current.Hash, "1", "1", settings[8] ?? (args[3] == "yes" ? Tray : null)
            };
            Require(desired[8] == null || desired[8].Length < 260, "The sign-in path is too long.");
        }
        tx.Proposed = desired;
        tx.After = Array.ConvertAll(source, s => s == null ? null : Hash(s));
        if (!remove) {
            Require(tx.After[Image] == r.Current.Hash && tx.After[Remove] == r.Current.Uninstall &&
                tx.After[License] != null && tx.After[License] == r.Current.LicenseHash &&
                tx.After[Notices] != null && tx.After[Notices] == r.Current.NoticesHash,
                "The verified package contents changed while preparing setup.");
            if (r.Previous != null && source[OldImage] != files[OldImage])
                Require(tx.After[OldImage] == r.Previous.Hash && tx.After[OldRemove] == r.Previous.Uninstall &&
                    tx.After[OldLicense] == r.Previous.LicenseHash && tx.After[OldNotices] == r.Previous.NoticesHash,
                    "The earlier build changed during preparation.");
        }
        Apply(tx, source);
    }
    [STAThread]
    static int Main(string[] args)
    {
        try {
            Require(args.Length == 4 && Environment.Is64BitProcess, "Use the Windows x64 package.");
#if FIXTURE
            string name = Identity + ".test." + Config.Id;
#else
            string name = Identity;
#endif
            using (var gate = new Mutex(false, @"Local\" + name + ".setup")) {
                bool acquired;
                try { acquired = gate.WaitOne(0); } catch (AbandonedMutexException) { acquired = true; }
                Require(acquired, "Another setup is already running.");
                try { new Lifecycle().Run(args); }
                finally { gate.ReleaseMutex(); }
            }
            Console.WriteLine("Agent Harness Desktop setup completed.");
#if FIXTURE
            TestResult(0);
#endif
            return 0;
        } catch (Exception ex) {
#if FIXTURE
            if (Environment.GetEnvironmentVariable("AGENT_SETUP_FIXTURE") == Config.Id) {
                string report = Path.Combine(Config.Root, "fixture-error.txt");
                Check(report);
                File.WriteAllText(report, ex.ToString());
                TestResult(2);
            }
#endif
            Console.WriteLine(ex is InvalidOperationException ? ex.Message :
                "Check folder access, close the app from the tray and run the same package again. Preserve the setup folder.");
            return 2;
        }
    }
}
