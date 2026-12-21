// Direction B: C# is the exe (Native AOT) and statically links the Rust engine (libengine.a).
using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

unsafe static partial class E
{
    [LibraryImport("engine")] public static partial void* latch_world_new(nuint n);
    [LibraryImport("engine")] public static partial nuint latch_page_count(void* w);
    [LibraryImport("engine")] public static partial nuint latch_page(void* w, nuint p, int** cur, int** nxt);
    [LibraryImport("engine")] public static partial int latch_get(void* w, nuint i);
    [LibraryImport("engine")] public static partial void latch_set(void* w, nuint i, int v);
    [LibraryImport("engine", EntryPoint = "latch_get"), SuppressGCTransition] public static partial int latch_get_fast(void* w, nuint i);
    [LibraryImport("engine", EntryPoint = "latch_set"), SuppressGCTransition] public static partial void latch_set_fast(void* w, nuint i, int v);
    [LibraryImport("engine")] public static partial void latch_swap(void* w);
    [LibraryImport("engine")] public static partial long latch_checksum(void* w);
}
unsafe static class P
{
    static void Run(string name, nuint n, delegate*<void*, nuint, void> f)
    {
        void* w = E.latch_world_new(n);
        for (int i = 0; i < 20; i++) { f(w, n); E.latch_swap(w); }
        const int ticks = 500; var ts = new double[ticks];
        for (int t = 0; t < ticks; t++) { long s = Stopwatch.GetTimestamp(); f(w, n); ts[t] = Stopwatch.GetElapsedTime(s).TotalMilliseconds; E.latch_swap(w); }
        Array.Sort(ts);
        Console.WriteLine($"{name,-58} {ts[ticks / 2],9:F3} ms/tick {ts[ticks / 2] * 1e6 / n,7:F2} ns/entity  (max {ts[ticks - 1]:F3} ms) check={E.latch_checksum(w)}");
    }
    static void Pages(void* w, nuint n)
    {
        nuint pc = E.latch_page_count(w);
        for (nuint p = 0; p < pc; p++)
        {
            int* c; int* x; nuint rows = E.latch_page(w, p, &c, &x);
            var cs = new ReadOnlySpan<int>(c, (int)rows); var xs = new Span<int>(x, (int)rows);
            for (int i = 0; i < cs.Length; i++) xs[i] = cs[i] + 3;
        }
    }
    static void PerEntity(void* w, nuint n) { for (nuint i = 0; i < n; i++) E.latch_set(w, i, E.latch_get(w, i) + 3); }
    static void PerEntityFast(void* w, nuint n) { for (nuint i = 0; i < n; i++) E.latch_set_fast(w, i, E.latch_get_fast(w, i) + 3); }
    static void Main()
    {
        foreach (nuint n in new nuint[] { 10_000, 100_000 })
        {
            Console.WriteLine($"\n== {n} entities, 500 ticks (median tick) ==");
            Run("C# exe: one call per page, span over Rust memory", n, &Pages);
            Run("C# exe: C# -> Rust get+set per entity (static link)", n, &PerEntity);
            Run("  same, SuppressGCTransition", n, &PerEntityFast);
        }
    }
}
