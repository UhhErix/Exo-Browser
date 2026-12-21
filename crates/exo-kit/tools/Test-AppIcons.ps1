[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Icon,
    [Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Binary,
    [uint16]$ResourceId = 0
)
$ErrorActionPreference = 'Stop'
if (-not ('ExoIconResources' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using static System.Buffers.Binary.BinaryPrimitives;

public static class ExoIconResources
{
    private delegate bool ResourceName(IntPtr module, IntPtr type, IntPtr name, IntPtr param);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr LoadLibraryEx(string path, IntPtr file, uint flags);
    [DllImport("kernel32")]
    private static extern bool FreeLibrary(IntPtr module);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool EnumResourceNames(IntPtr module, IntPtr type, ResourceName visit, IntPtr param);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr FindResource(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32", SetLastError = true)]
    private static extern uint SizeofResource(IntPtr module, IntPtr resource);
    [DllImport("kernel32", SetLastError = true)]
    private static extern IntPtr LoadResource(IntPtr module, IntPtr resource);
    [DllImport("kernel32")]
    private static extern IntPtr LockResource(IntPtr data);

    [DllImport("user32", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr LoadImage(IntPtr module, IntPtr name, uint type, int w, int h, uint flags);
    [DllImport("user32", SetLastError = true)]
    private static extern bool DestroyIcon(IntPtr icon);

    private static byte[] Bytes(IntPtr module, IntPtr resource)
    {
        if (resource == IntPtr.Zero) throw new Win32Exception();
        var size = SizeofResource(module, resource);
        var data = LockResource(LoadResource(module, resource));
        if (data == IntPtr.Zero || size == 0) throw new Win32Exception();
        var bytes = new byte[size];
        Marshal.Copy(data, bytes, 0, bytes.Length);
        return bytes;
    }

    private static int Side(ReadOnlySpan<byte> entry)
    {
        if (entry[0] != entry[1]) throw new InvalidDataException("Non-square icon");
        return entry[0] == 0 ? 256 : (int)entry[0];
    }

    public static int Verify(string path, byte[] ico, ushort resourceId)
    {
        var module = LoadLibraryEx(path, IntPtr.Zero, 0x22);
        if (module == IntPtr.Zero) throw new Win32Exception();
        try
        {
            IntPtr name = (IntPtr)resourceId;
            if (resourceId == 0)
            {
                EnumResourceNames(module, (IntPtr)14, (m, t, n, p) =>
                {
                    if ((ulong)n > ushort.MaxValue) return true;
                    name = n;
                    return false;
                }, IntPtr.Zero);
            }
            if (name == IntPtr.Zero) throw new InvalidDataException($"{path} has no numbered icon group");
            var group = Bytes(module, FindResource(module, name, (IntPtr)14));
            int count = ReadUInt16LittleEndian(ico.AsSpan(4));
            int found = ReadUInt16LittleEndian(group.AsSpan(4));
            if (count < 1 || count != found)
                throw new InvalidDataException($"{path} has {found} frames, expected {count}");
            var expected = new Dictionary<int, ReadOnlyMemory<byte>>();
            for (int i = 0; i < count; i++)
            {
                var entry = ico.AsSpan(6 + 16 * i, 16);
                int size = ReadInt32LittleEndian(entry.Slice(8));
                int offset = ReadInt32LittleEndian(entry.Slice(12));
                expected.Add(Side(entry), ico.AsMemory(offset, size));
            }
            for (int i = 0; i < found; i++)
            {
                var entry = group.AsSpan(6 + 14 * i, 14);
                var side = Side(entry);
                var id = ReadUInt16LittleEndian(entry.Slice(12));
                var bytes = Bytes(module, FindResource(module, (IntPtr)id, (IntPtr)3));
                if (!expected.Remove(side, out var frame) || !frame.Span.SequenceEqual(bytes)
                    || bytes.Length != ReadInt32LittleEndian(entry.Slice(8)))
                    throw new InvalidDataException($"{path} has an unexpected {side} px icon");
                var icon = LoadImage(module, name, 1, side, side, 0);
                if (icon == IntPtr.Zero)
                    throw new Win32Exception(Marshal.GetLastWin32Error(), $"{path} could not load {side} px");
                if (!DestroyIcon(icon)) throw new Win32Exception();
            }
            return found;
        }
        finally
        {
            FreeLibrary(module);
        }
    }
}
"@
}

$ico = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Icon).Path)
foreach ($file in $Binary) {
    $path = (Resolve-Path -LiteralPath $file).Path
    $count = [ExoIconResources]::Verify($path, $ico, $ResourceId)
    Write-Output "$path matched $count embedded frames"
}
