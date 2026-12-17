using System;
using System.Runtime;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

// Function table the Rust engine hands to C# at init (C# -> Rust calls).
[StructLayout(LayoutKind.Sequential)]
public unsafe struct EngineApi
{
    public delegate* unmanaged<void*, nuint, int> Get;
    public delegate* unmanaged<void*, nuint, int, void> Set;
}

public static unsafe class Exports
{
    static EngineApi api;
    static object[] ring = new object[50_000];
    static int ringPos;
    sealed class Bullet { public int X, Y, Vx, Vy; public long Pad; }

    [UnmanagedCallersOnly(EntryPoint = "gl_init")]
    public static int Init(EngineApi* a) { api = *a; return 1; }

    // Per-entity call: engine calls C# once per entity.
    [UnmanagedCallersOnly(EntryPoint = "gl_update_one")]
    public static int UpdateOne(int cur) => cur + 3;

    // Per-page call: engine hands C# a span of "current" and a span of "next".
    [UnmanagedCallersOnly(EntryPoint = "gl_update_page")]
    public static void UpdatePage(int* cur, int* nxt, nuint n)
    {
        var c = new ReadOnlySpan<int>(cur, (int)n);
        var x = new Span<int>(nxt, (int)n);
        for (int i = 0; i < c.Length; i++) x[i] = c[i] + 3;
    }

    // Handle-style API: C# calls back into Rust per entity for get and set.
    [UnmanagedCallersOnly(EntryPoint = "gl_update_via_engine")]
    public static void UpdateViaEngine(void* w, nuint n)
    {
        var get = api.Get; var set = api.Set;
        for (nuint i = 0; i < n; i++) set(w, i, get(w, i) + 3);
    }

    // Same, but the call skips the GC mode switch (SuppressGCTransition calling convention).
    [UnmanagedCallersOnly(EntryPoint = "gl_update_via_engine_fast")]
    public static void UpdateViaEngineFast(void* w, nuint n)
    {
        var get = (delegate* unmanaged[SuppressGCTransition]<void*, nuint, int>)api.Get;
        var set = (delegate* unmanaged[SuppressGCTransition]<void*, nuint, int, void>)api.Set;
        for (nuint i = 0; i < n; i++) set(w, i, get(w, i) + 3);
    }

    // Typical sloppy gameplay code: allocates `count` small objects per tick, keeps last 50k alive.
    [UnmanagedCallersOnly(EntryPoint = "gl_alloc_tick")]
    public static void AllocTick(int count)
    {
        for (int i = 0; i < count; i++)
        {
            ring[ringPos] = new Bullet { X = i };
            ringPos = (ringPos + 1) % ring.Length;
        }
    }

    [UnmanagedCallersOnly(EntryPoint = "gl_gc_count")]
    public static int GcCount(int gen) => GC.CollectionCount(gen);

    [UnmanagedCallersOnly(EntryPoint = "gl_gc_info")]
    public static long GcInfo(int what) => what switch
    {
        0 => (long)GC.GetTotalPauseDuration().TotalMicroseconds,
        1 => GCSettings.IsServerGC ? 1 : 0,
        2 => (long)GCSettings.LatencyMode,
        _ => GC.GetTotalAllocatedBytes(),
    };
}
public static class Throwing
{
    [UnmanagedCallersOnly(EntryPoint = "gl_throw")]
    public static int Throw(int x) { if (x > 0) throw new InvalidOperationException("gameplay bug"); return 0; }
}
