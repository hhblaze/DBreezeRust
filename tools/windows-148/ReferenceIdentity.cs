using System.Reflection;
using System.Security.Cryptography;

// This comparison has its own pin. Do not change the interop acceptance reference.
internal static class ReferenceIdentity
{
    internal static (string, string, string, bool) Check(Assembly assembly)
    {
        string sha = Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(assembly.Location)));
        string version = assembly.GetName().Version!.ToString();
        if (version != "1.148.2026.1225" ||
            sha is not ("D9EDA9524CAB301BEAB83B7674FA371E97E5609B09F282EE8F43BEC99C57749A"
                     or "A9B6AC2DB848E6470AC96DFFEE47119B8214E899A86282364D301D267A4FDA72"))
            throw new InvalidDataException($"Unexpected DBreeze {version} {sha}");
        return ("1.148", version, sha, false);
    }
}
