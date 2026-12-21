using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

// Process.MainWindowHandle can pick Rune's cloaked event target. Closing
// that helper strands the browser and disconnects its background work.
public static class ExoBrowserWindow
{
    private delegate bool Visit(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(Visit callback, IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] private static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr window, uint command);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetClassName(IntPtr window, StringBuilder name, int length);
    [DllImport("user32.dll")] private static extern bool PostMessageW(IntPtr window, uint message, UIntPtr w, IntPtr l);

    private static bool Matches(IntPtr window, int processId)
    {
        const uint GW_OWNER = 4;
        uint pid;
        if (GetWindowThreadProcessId(window, out pid) == 0 || pid != processId ||
            !IsWindowVisible(window) || GetWindow(window, GW_OWNER) != IntPtr.Zero) return false;
        var name = new StringBuilder(64);
        return GetClassName(window, name, name.Capacity) > 0 && name.ToString() == "RuneWindow";
    }

    // Only one unowned Rune window is expected. Leave an unfamiliar build
    // or a browser with an open modal dialog for the user to close.
    public static IntPtr Find(Process browser)
    {
        if (browser.HasExited) return IntPtr.Zero;
        var found = IntPtr.Zero;
        bool complete = EnumWindows(delegate(IntPtr window, IntPtr data) {
            if (!Matches(window, browser.Id)) return true;
            if (found != IntPtr.Zero) return false;
            found = window;
            return true;
        }, IntPtr.Zero);
        return complete && !browser.HasExited ? found : IntPtr.Zero;
    }

    public static bool RequestClose(Process browser)
    {
        const uint WM_CLOSE = 0x0010;
        var window = Find(browser);
        return window != IntPtr.Zero && IsWindowEnabled(window) && !browser.HasExited &&
            Matches(window, browser.Id) && PostMessageW(window, WM_CLOSE, UIntPtr.Zero, IntPtr.Zero);
    }
}
