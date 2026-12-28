using System;
using System.IO;
using System.Threading;

public static class Codex {
    private static bool HasEmptyVersionInput() {
        using (Stream input = Console.OpenStandardInput()) {
            int current = input.ReadByte();
            if (current == -1) return true;

            string encodedPreamble = Environment.GetEnvironmentVariable("TAVLUK_TEST_STDIN_PREAMBLE");
            if (String.IsNullOrEmpty(encodedPreamble)) return false;
            foreach (byte expected in Convert.FromBase64String(encodedPreamble)) {
                if (current != expected) return false;
                current = input.ReadByte();
            }
            return current == -1;
        }
    }

    public static int Main(string[] args) {
        string log = Environment.GetEnvironmentVariable("TAVLUK_TEST_LOG");
        if (args.Length == 1 && args[0] == "--version") {
            File.AppendAllText(log, "probe\n");
            if (!HasEmptyVersionInput()) return 1;
            switch (Environment.GetEnvironmentVariable("TAVLUK_TEST_VERSION")) {
                case "old": Console.WriteLine("codex-cli 0.180.1"); break;
                case "extra": Console.WriteLine("codex-cli 0.180.0\n"); break;
                case "fail": Console.WriteLine("codex-cli 0.180.0"); return 1;
                case "hang": Thread.Sleep(10000); break;
                default: Console.WriteLine("codex-cli 0.180.0"); break;
            }
            return 0;
        }
        File.WriteAllText(Environment.GetEnvironmentVariable("TAVLUK_TEST_ARGUMENTS"), String.Join("\0", args));
        return 37;
    }
}
