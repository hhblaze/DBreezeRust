using System.Reflection;
using System.Reflection.Emit;

// Link reference members to direct call sites in the compiled Oracle.
// Closed generic calls share the definition token, overloads do not.
// This is a static inventory, not runtime or behavioral coverage.
sealed class ApiReferences
{
    readonly Dictionary<int, SortedSet<string>> sites = new();
    readonly Module reference;
    static readonly Dictionary<ushort, OpCode> Codes = typeof(OpCodes)
        .GetFields(BindingFlags.Static | BindingFlags.Public)
        .Where(f => f.FieldType == typeof(OpCode))
        .Select(f => (OpCode)f.GetValue(null)!)
        .ToDictionary(c => unchecked((ushort)c.Value));

    public ApiReferences(Assembly assembly)
    {
        reference = assembly.ManifestModule;
        const BindingFlags flags = BindingFlags.Public | BindingFlags.NonPublic |
            BindingFlags.Static | BindingFlags.Instance | BindingFlags.DeclaredOnly;
        foreach (var type in typeof(ApiReferences).Assembly.GetTypes())
        {
            var owner = type;
            while (owner.DeclaringType != null) owner = owner.DeclaringType;
            if (owner == typeof(ApiReferences)) continue;
            foreach (MethodBase method in type.GetMethods(flags).Cast<MethodBase>().Concat(type.GetConstructors(flags)))
            {
                var il = method.GetMethodBody()?.GetILAsByteArray();
                if (il != null) Read(owner.Name, method, il);
            }
        }
    }

    void Record(int token, string caller)
    {
        if (!sites.TryGetValue(token, out var group))
            sites.Add(token, group = new(StringComparer.Ordinal));
        group.Add(caller);
    }

    void Read(string caller, MethodBase method, byte[] il)
    {
        int p = 0;
        while (p < il.Length)
        {
            ushort code = il[p++];
            if (code == 0xfe) code = (ushort)(0xfe00 | il[p++]);
            var op = Codes[code];
            if (op.OperandType is OperandType.InlineMethod or OperandType.InlineField)
            {
                var member = method.Module.ResolveMember(BitConverter.ToInt32(il, p),
                    method.DeclaringType?.GetGenericArguments(), method.IsGenericMethod ? method.GetGenericArguments() : null);
                if (member?.Module == reference)
                {
                    Record(member.MetadataToken, caller);
                    if (member.DeclaringType != null) Record(member.DeclaringType.MetadataToken, caller);
                }
            }
            int size = op.OperandType switch
            {
                OperandType.InlineNone => 0,
                OperandType.ShortInlineBrTarget or OperandType.ShortInlineI or OperandType.ShortInlineVar => 1,
                OperandType.InlineVar => 2,
                OperandType.InlineMethod or OperandType.InlineField or OperandType.InlineBrTarget
                    or OperandType.InlineI or OperandType.InlineSig or OperandType.InlineString
                    or OperandType.InlineTok or OperandType.InlineType or OperandType.ShortInlineR => 4,
                OperandType.InlineI8 or OperandType.InlineR => 8,
                OperandType.InlineSwitch => checked(4 + 4 * BitConverter.ToInt32(il, p)),
                _ => throw new InvalidDataException($"Unknown operand of {op} in {method}")
            };
            p = checked(p + size);
            if (p > il.Length || size < 0) throw new InvalidDataException($"Bad IL in {method}");
        }
    }

    public string Sites(MemberInfo member)
    {
        IEnumerable<MemberInfo> targets = member switch
        {
            PropertyInfo p => p.GetAccessors(),
            EventInfo e => new[] { e.AddMethod, e.RemoveMethod, e.RaiseMethod }.OfType<MethodInfo>(),
            _ => [member]
        };
        var callers = new SortedSet<string>(StringComparer.Ordinal);
        foreach (var target in targets)
            if (sites.TryGetValue(target.MetadataToken, out var group)) callers.UnionWith(group);
        return callers.Count == 0 ? "-" : string.Join(",", callers);
    }
}
