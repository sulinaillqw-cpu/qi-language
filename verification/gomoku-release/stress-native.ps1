$ErrorActionPreference = 'Stop'
if (-not ('QiStressNative' -as [type])) {
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class QiStressNative {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr w, out Rect r);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr w, ref Point p);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w, out uint pid);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr w, int command);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point p);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint dx,uint dy,uint data,UIntPtr extra);
    [DllImport("user32.dll",SetLastError=true)] public static extern bool PostMessage(IntPtr w,uint message,IntPtr wp,IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr window);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr window,IntPtr dc);
    [DllImport("gdi32.dll")] public static extern uint GetPixel(IntPtr dc,int x,int y);
    [DllImport("kernel32.dll",SetLastError=true)] public static extern bool IsProcessInJob(IntPtr process,IntPtr job,out bool result);
    [DllImport("kernel32.dll",SetLastError=true)] public static extern IntPtr OpenThread(uint access,bool inherit,uint id);
    [DllImport("kernel32.dll")] public static extern int GetThreadDescription(IntPtr thread,out IntPtr description);
    [DllImport("kernel32.dll")] public static extern IntPtr LocalFree(IntPtr memory);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll",SetLastError=true)] public static extern uint SuspendThread(IntPtr thread);
    [DllImport("kernel32.dll",SetLastError=true)] public static extern uint ResumeThread(IntPtr thread);
    public static string ThreadName(IntPtr thread) {
        IntPtr text;
        if(GetThreadDescription(thread,out text)<0) return "";
        try { return Marshal.PtrToStringUni(text) ?? ""; } finally { LocalFree(text); }
    }
    public static void CheckWindow(IntPtr window,int expectedPid,int x,int y) {
        uint owner; GetWindowThreadProcessId(window,out owner);
        if(owner!=expectedPid) throw new InvalidOperationException("Window owner differs from the owned process.");
        Rect bounds;
        if(!GetClientRect(window,out bounds)||x<0||y<0||x>=bounds.Right||y>=bounds.Bottom) throw new InvalidOperationException("Input outside owned client.");
    }
    public static void Click(IntPtr window,int expectedPid,int x,int y,int downMilliseconds=8,int afterMilliseconds=20) {
        SetThreadDpiAwarenessContext(new IntPtr(-4));
        CheckWindow(window,expectedPid,x,y);
        Point old; if(!GetCursorPos(out old)) throw new InvalidOperationException("Cursor position unavailable.");
        Point point=new Point{X=x,Y=y}; if(!ClientToScreen(window,ref point)) throw new InvalidOperationException("Client conversion failed.");
        try {
            if(!SetCursorPos(point.X,point.Y)) throw new InvalidOperationException("Cursor placement failed.");
            mouse_event(2,0,0,0,UIntPtr.Zero); Thread.Sleep(downMilliseconds);
            mouse_event(4,0,0,0,UIntPtr.Zero); Thread.Sleep(afterMilliseconds);
        } finally { mouse_event(4,0,0,0,UIntPtr.Zero); SetCursorPos(old.X,old.Y); }
    }
    private static void Spin(int milliseconds) { var w=System.Diagnostics.Stopwatch.StartNew(); while(w.ElapsedMilliseconds<milliseconds) Thread.SpinWait(100); }
    public static double[] PauseObserveAndCancel(IntPtr window,int pid,IntPtr worker) {
        SetThreadDpiAwarenessContext(new IntPtr(-4));
        CheckWindow(window,pid,345,477); CheckWindow(window,pid,560,30);
        Point oldCursor; GetCursorPos(out oldCursor);
        Point board=new Point{X=345,Y=477}, cancel=new Point{X=560,Y=30}, probe=new Point{X=540,Y=25};
        ClientToScreen(window,ref board); ClientToScreen(window,ref cancel); ClientToScreen(window,ref probe);
        IntPtr dc=GetDC(IntPtr.Zero);
        if(dc==IntPtr.Zero) throw new InvalidOperationException("Display pixel probe unavailable.");
        uint previous=SuspendThread(worker);
        if(previous!=0) { if(previous!=uint.MaxValue) ResumeThread(worker); ReleaseDC(IntPtr.Zero,dc); throw new InvalidOperationException("Worker pause failed."); }
        var watch=System.Diagnostics.Stopwatch.StartNew(); bool seen=false; double at=-1;
        try {
            SetCursorPos(board.X,board.Y); mouse_event(2,0,0,0,UIntPtr.Zero); Spin(8); mouse_event(4,0,0,0,UIntPtr.Zero);
            while(watch.ElapsedMilliseconds<500) {
                uint c=GetPixel(dc,probe.X,probe.Y);
                if(c!=uint.MaxValue && (c&255)>170 && ((c>>8)&255)>170 && ((c>>16)&255)>170) {seen=true;at=watch.Elapsed.TotalMilliseconds;break;}
                Thread.Sleep(1);
            }
            if(seen) {
                IntPtr position=new IntPtr((30<<16)|560);
                PostMessage(window,0x0200,IntPtr.Zero,position);
                PostMessage(window,0x0201,new IntPtr(1),position); Thread.Sleep(8);
                PostMessage(window,0x0202,IntPtr.Zero,position); Thread.Sleep(60);
            }
        } finally { ResumeThread(worker); ReleaseDC(IntPtr.Zero,dc); mouse_event(4,0,0,0,UIntPtr.Zero); SetCursorPos(oldCursor.X,oldCursor.Y); }
        return new double[]{seen?1:0,at,watch.Elapsed.TotalMilliseconds};
    }
    public static bool BusyButtonVisible(IntPtr window,int pid) {
        SetThreadDpiAwarenessContext(new IntPtr(-4)); CheckWindow(window,pid,540,25);
        Point point=new Point{X=540,Y=25}; ClientToScreen(window,ref point);
        IntPtr dc=GetDC(IntPtr.Zero);
        if(dc==IntPtr.Zero) return false;
        try { uint c=GetPixel(dc,point.X,point.Y); return c!=uint.MaxValue&&(c&255)>170&&((c>>8)&255)>170&&((c>>16)&255)>170; }
        finally {ReleaseDC(IntPtr.Zero,dc);}
    }
    public static uint OwnedPixel(IntPtr window,int pid,int x,int y) {
        SetThreadDpiAwarenessContext(new IntPtr(-4)); CheckWindow(window,pid,x,y);
        Point point=new Point{X=x,Y=y}; if(!ClientToScreen(window,ref point)) throw new InvalidOperationException("Client conversion failed.");
        IntPtr dc=GetDC(IntPtr.Zero); if(dc==IntPtr.Zero) throw new InvalidOperationException("Pixel probe unavailable.");
        try {uint color=GetPixel(dc,point.X,point.Y);if(color==uint.MaxValue)throw new InvalidOperationException("Pixel probe failed.");return color;}
        finally {ReleaseDC(IntPtr.Zero,dc);}
    }
}
'@
}
[void][QiStressNative]::SetThreadDpiAwarenessContext([IntPtr](-4))

function Get-OwnedWindow([Diagnostics.Process]$Owned) {
    $Owned.Refresh()
    if($Owned.HasExited){throw ('Owned process exited unexpectedly: '+$Owned.ExitCode)}
    if($Owned.Path -ne 'F:\qi语言\五子棋.exe'){throw 'Unexpected owned executable.'}
    if($Owned.MainWindowTitle -ne 'Qi 五子棋'){throw 'Unexpected app title.'}
    $window=$Owned.MainWindowHandle
    [uint32]$owner=0
    $null=[QiStressNative]::GetWindowThreadProcessId($window,[ref]$owner)
    if($owner -ne $Owned.Id){throw 'Unexpected window owner.'}
    return $window
}

function Focus-OwnedWindow([Diagnostics.Process]$Owned) {
    $window=Get-OwnedWindow $Owned
    [void][QiStressNative]::ShowWindow($window,9)
    [void][QiStressNative]::SetWindowPos($window,[IntPtr](-1),0,0,0,0,0x43)
    [void][QiStressNative]::SetForegroundWindow($window)
    Start-Sleep -Milliseconds 80
    return $window
}

function Save-OwnedClient([Diagnostics.Process]$Owned,[string]$Path) {
    $full=[IO.Path]::GetFullPath($Path)
    if(-not $full.StartsWith('F:\qi语言\verification\releases\',[StringComparison]::OrdinalIgnoreCase)){throw 'Client capture is outside the release evidence boundary.'}
    for($cursor=$full;$cursor;$cursor=[IO.Path]::GetDirectoryName($cursor)){
        if(Test-Path -LiteralPath $cursor){if(((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)-ne 0){throw 'Client capture has a reparse ancestor.'}}
    }
    $window=Get-OwnedWindow $Owned
    $client=[QiStressNative+Rect]::new()
    $origin=[QiStressNative+Point]::new()
    if(-not [QiStressNative]::GetClientRect($window,[ref]$client) -or -not [QiStressNative]::ClientToScreen($window,[ref]$origin)){throw 'Client bounds unavailable.'}
    if($client.Right -lt 300 -or $client.Bottom -lt 300){throw 'Client is not visible.'}
    Add-Type -AssemblyName System.Drawing
    $bitmap=[Drawing.Bitmap]::new($client.Right,$client.Bottom)
    $graphics=[Drawing.Graphics]::FromImage($bitmap)
    $stream=$null
    try {
        $graphics.CopyFromScreen($origin.X,$origin.Y,0,0,$bitmap.Size)
        $stream=[IO.File]::Open($Path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        $bitmap.Save($stream,[Drawing.Imaging.ImageFormat]::Png)
    } finally { if($stream){$stream.Dispose()};$graphics.Dispose();$bitmap.Dispose() }
    [pscustomobject]@{path=$Path;width=$client.Right;height=$client.Bottom;sha256=(Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash}
}
