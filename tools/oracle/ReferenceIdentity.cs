using System.Reflection;
using System.Security.Cryptography;

internal static class ReferenceIdentity
{
    internal static string Baseline { get; private set; }
    internal static bool HasV1Fixes => Baseline is "interop" or "1.145" or "1.146" or "1.147" or "1.148" or "1.149";
    internal static (string baseline, string version, string sha, bool hooks) Check(Assembly asm)
    {
        var sha = Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(asm.Location)));
        var metadata = Assembly.GetExecutingAssembly().GetCustomAttributes<AssemblyMetadataAttribute>()
            .ToDictionary(item => item.Key, item => item.Value);
        var baseline = metadata["DBreezeBaseline"];
        var (version, hash) = baseline switch {
            "interop" => (metadata["InteropVersion"], metadata["InteropHash"]),
            "1.149" => ("1.149.2026.1227", "1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A"),
            "1.148" => ("1.148.2026.1225", "7FA760AD4C9290DE068EA7ECA26D48BF61A24A170C5908224147578BBC86F456"),
            "1.147" => ("1.147.2026.1224", "DD46F95516C34A0B6C1F0FA883C502EF4443AB6D4C5FCC4FC29E9AE0B27A7534"),
            "1.146" => ("1.146.2026.1224", "521D2FE5A21AB16FAEE4F8A2B0A8C56ABB143A86712D8B719AE88B5B9072A496"),
            "1.145" => ("1.145.2026.1224", "1BDC6619A1306D63CB9D57EBCCB16B06CE97134E14CB92ED8F19E8B366EEE0E7"),
            "1.144" => ("1.144.2026.1223", "5A09F024B3C169601AE75BCCC133A20835A0E6B393D7EE6A72E3699A68BAE4B3"),
            "1.143" => ("1.143.2026.1203", "83BBA09C5940B2EA3D00005470269CA7B57054B0F0EAB3741BE6C5CFB695045C"),
            "1.138" => ("1.138.2026.603", "160C80EFA9A21C04BBFBF0FF284BF92B5E87CD053C188C5145B0AFD366495C4C"),
            _ => throw new InvalidOperationException($"Unknown DBreeze baseline {baseline}")
        };
        // A hook probe carries its own build hash. Environment variables cannot
        // turn an ordinary comparison into a test against an unpinned rebuild.
        var hooks = metadata.TryGetValue("DBreezeHookHash", out var hookHash);
        if (baseline == "interop")
        {
            var handler = asm.GetType("DBreeze.Storage.DurabilityTestHooks")?
                .GetField("Handler", BindingFlags.Static | BindingFlags.NonPublic);
            if (sha != hash || hooks != (handler != null))
                throw new InvalidOperationException("Wrong interop assembly or durability hook mode.");
        }
        if (asm.GetName().Version!.ToString() != version || sha != (hooks ? hookHash : hash) ||
            (hooks && baseline == "1.149" && sha != "C135FF42F46CFFF190205D835D5BFA776835A6E3B51CE0F6724DF8282AF705EF") ||
            (hooks && sha != Environment.GetEnvironmentVariable("DBREEZE_REFERENCE_SHA256")))
            throw new Exception($"Unexpected assembly {asm.FullName} {sha}, expected {version} {hookHash ?? hash}");
        Baseline = baseline;
        return (baseline, version, sha, hooks);
    }
}
