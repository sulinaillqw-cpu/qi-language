// Independent Windows host for the native Qi ABI. Build only via measure-latency.ps1.
// Each sample times a whole loop. Validate results before accepting its denominator.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static unsafe class QiTiming
{
    static void Require(bool test, string name)
    {
        if (!test) throw new InvalidOperationException("Qi measurement failed: " + name);
    }

    static double Elapsed(long start, long calls) =>
        (Stopwatch.GetTimestamp() - start) * 1e9 / Stopwatch.Frequency / calls;

    public static Dictionary<string, double[]> Run(string dll, string artifact, int samples)
    {
        var lib = NativeLibrary.Load(dll);
        IntPtr Symbol(string name) => NativeLibrary.GetExport(lib, "qi_runtime_" + name);
        var load = (delegate* unmanaged<long*,byte*,long,long*,long>)Symbol("load_artifact");
        var bind = (delegate* unmanaged<long*,long,byte*,long,long,long,long*,long>)Symbol("bind_function");
        var release = (delegate* unmanaged<long*,long,long,long,long,long,long,long>)Symbol("buffer_free");
        var freeProgram = (delegate* unmanaged<long,long>)Symbol("program_free");
        var freeFunction = (delegate* unmanaged<long,long>)Symbol("function_free");
        var single = (delegate* unmanaged<long,long*,long,long*,long,long*,long,long,long,long>)Symbol("invoke_pod");
        var batch = (delegate* unmanaged<long,long,long*,long,long*,long,long*,long*,long,long,long,long>)Symbol("invoke_pod_batch");
        var encode = (delegate* unmanaged<byte*,long,ushort*,ushort*,uint*,long,long>)Symbol("hanzi5_encode_soa");
        var scan = (delegate* unmanaged<ushort*,uint*,long,long,long,long,long>)Symbol("hanzi5_scan_swar");
        var intent = (delegate* unmanaged<byte*,long,long*,long*,long>)Symbol("hanzi5_intent");
        var results = new Dictionary<string,double[]>();
        foreach (var key in new[]{"single_ns","batch1024_ns","scan65536_ns","dual65536_ns","intent_ns"})
            results[key] = new double[samples];
        long program = 0, function = 0;
        long* ret = stackalloc long[4];
        try {
            byte[] bc = File.ReadAllBytes(artifact);
            fixed(byte* ptr = bc) load(ret, ptr, bc.Length, &program);
            release(ret,0,0,0,0,0,0);
            Require(program != 0, "load artifact");
            byte[] name = Encoding.UTF8.GetBytes("shipping");
            fixed(byte* ptr = name) bind(ret,program,ptr,name.Length,0,0,&function);
            release(ret,0,0,0,0,0,0);
            Require(function != 0, "bind shipping");

            const int n=65536, width=1024;
            var text = Encoding.UTF8.GetBytes(new string('粒', n));
            var phrase = Encoding.UTF8.GetBytes("粒子重力银行行走音乐快乐计算语言");
            for (int i=0; i<text.Length; i++) text[i]=phrase[i%phrase.Length];
            var query = Encoding.UTF8.GetBytes("查一下银行余额");
            long* input = stackalloc long[width];
            long* output = stackalloc long[width];
            long* frame = stackalloc long[8];
            long* meta = stackalloc long[8];
            for (int j=0;j<width;j++) input[j]=j%173;
            fixed (byte* src = text, q = query)
            fixed (ushort* id = new ushort[n], py = new ushort[n])
            fixed (uint* wb = new uint[n]) {
                // Deterministic random data and every remainder, including high flag bits.
                var rng = new Random(763);
                for (int j=0;j<n;j++) {
                    py[j]=(ushort)(rng.Next(65536) | 0x8000);
                    wb[j]=(uint)rng.Next() | 0x80000000U;
                }
                foreach (int size in new[]{1,2,3,4,5,7,8,15,16,31,32,33,255,4095,4096,4097,65535,n}) {
                    int expected=0, either=0;
                    for (int j=0;j<size;j++) {
                        bool a=(py[j]&4095)==(py[0]&4095);
                        if (a) expected++;
                        if (a || (wb[j]&1023)==(wb[0]&1023)) either++;
                    }
                    Require(scan(py,wb,size,py[0],wb[0],0)==expected, "pinyin vs scalar");
                    Require(scan(py,wb,size,py[0],wb[0],1)==either, "dual vs scalar");
                }
                Require(encode(src,n,id,py,wb,0)==n, "encode");
                int hits=0, dual=0;
                for (int j=0;j<n;j++) {
                    bool a=(py[j]&4095)==(py[0]&4095);
                    if (a) hits++;
                    if (a || (wb[j]&1023)==(wb[0]&1023)) dual++;
                }
                Require(hits==8192 && dual==8192, "real Hanzi data");
                for (int s=-1;s<samples;s++) {
                    long written=0, completed=0, sum=0, x=0, y=0;
                    const int calls=500000, batches=4096, scans=256, queries=500;
                    long start=Stopwatch.GetTimestamp();
                    for (int i=0;i<calls;i++) {
                        x=i&127;
                        long rc=single(function,&x,8,&y,8,&written,50000000,0,0);
                        if (rc!=0 || written!=8 || y!=(x>=100 ? x : x+8)) throw new Exception("single result");
                        sum+=y;
                    }
                    double one=Elapsed(start,calls);
                    Require(sum>0, "POD checksum");
                    start=Stopwatch.GetTimestamp();
                    for (int i=0;i<batches;i++) {
                        input[0]=i&127;
                        long rc=batch(function,width,input,width*8,output,width*8,&completed,&written,50000000,0,0);
                        if (rc!=0 || written!=width*8 || completed!=width || output[0]!=(input[0]>=100?input[0]:input[0]+8))
                            throw new Exception("batch status");
                    }
                    double many=Elapsed(start,batches);
                    for (int j=0;j<width;j++)
                        Require(output[j]==(input[j]>=100?input[j]:input[j]+8),"batch result");
                    for (int mode=0;mode<2;mode++) {
                        start=Stopwatch.GetTimestamp();
                        for (int i=0;i<scans;i++) {
                            long actual=scan(py,wb,n,py[0],wb[0],mode);
                            if (actual!=(mode==0?hits:dual)) throw new Exception("scan result");
                        }
                        double ns=Elapsed(start,scans);
                        if (s>=0) results[mode==0?"scan65536_ns":"dual65536_ns"][s]=ns;
                    }
                    start=Stopwatch.GetTimestamp();
                    for (int i=0;i<queries;i++) {
                        if (intent(q,query.Length,frame,meta)!=0 || frame[0]!=1 || frame[1]!=1)
                            throw new Exception("intent result");
                    }
                    double parsed=Elapsed(start,queries);
                    if (s>=0) {
                        results["single_ns"][s]=one;
                        results["batch1024_ns"][s]=many;
                        results["intent_ns"][s]=parsed;
                    }
                }
            }
            return results;
        } finally {
            if (function!=0) freeFunction(function);
            if (program!=0) freeProgram(program);
            NativeLibrary.Free(lib);
        }
    }
}
