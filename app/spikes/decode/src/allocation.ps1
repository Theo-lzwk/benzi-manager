$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public static class BenchAllocation {
    [StructLayout(LayoutKind.Sequential)]
    private struct StandardInfo {
        public long AllocationSize;
        public long EndOfFile;
        public uint NumberOfLinks;
        public byte DeletePending;
        public byte Directory;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct CompressionInfo {
        public long CompressedFileSize;
        public ushort CompressionFormat;
        public byte CompressionUnitShift, ChunkShift, ClusterShift;
        public byte Reserved1, Reserved2, Reserved3;
    }

    [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint GetFileAttributesW(string path);

    [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(
        string path, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool ReadStandard(SafeFileHandle file, int kind, out StandardInfo data, int size);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool ReadCompression(SafeFileHandle file, int kind, out CompressionInfo data, int size);

    public static long AllocatedBytes(string path) {
        const uint SparseOrCompressed = 0x200 | 0x800;
        const uint ShareReadWriteDelete = 7;
        const uint OpenExisting = 3;
        const int FileStandardInfo = 1;
        const int FileCompressionInfo = 8;
        uint attributes = GetFileAttributesW(path);
        if (attributes == uint.MaxValue) throw new Win32Exception(Marshal.GetLastWin32Error());
        using (var file = CreateFileW(path, 0, ShareReadWriteDelete, IntPtr.Zero, OpenExisting, 0, IntPtr.Zero)) {
            if (file.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
            if ((attributes & SparseOrCompressed) != 0) {
                CompressionInfo info;
                if (!ReadCompression(file, FileCompressionInfo, out info, Marshal.SizeOf(typeof(CompressionInfo))))
                    throw new Win32Exception(Marshal.GetLastWin32Error());
                return info.CompressedFileSize;
            }
            StandardInfo standard;
            if (!ReadStandard(file, FileStandardInfo, out standard, Marshal.SizeOf(typeof(StandardInfo))))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            return standard.AllocationSize;
        }
    }
}
'@
$reader = [IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.Encoding]::UTF8)
$totals = [long[]]@(0, 0)
while ($null -ne ($line = $reader.ReadLine())) {
    $group = [int]::Parse($line.Substring(0, 1))
    $totals[$group] += [BenchAllocation]::AllocatedBytes($line.Substring(1))
}
$totals[0]
$totals[1]
