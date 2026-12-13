// Prefer a specific server type over a conflicting extension. Generic binary
// types do not identify a format, so the filename is the best hint available.
const formats: [string, string, string][] = [
  ["iso", "ISO Disk Image", "application/x-iso9660-image application/x-cd-image"],
  ["img", "Disk Image", "application/x-raw-disk-image"],
  ["dmg", "Apple Disk Image", "application/x-apple-diskimage"],
  ["vhd", "Virtual Hard Disk", "application/x-vhd"],
  ["vhdx", "Virtual Hard Disk (VHDX)", "application/x-vhdx"],
  ["vmdk", "VMware Disk Image", "application/x-vmdk"],
  ["zip", "ZIP Archive", "application/zip application/x-zip-compressed"],
  ["7z", "7-Zip Archive", "application/x-7z-compressed"],
  ["rar", "RAR Archive", "application/vnd.rar application/x-rar-compressed"],
  ["gz tgz", "Gzip Archive", "application/gzip application/x-gzip"],
  ["tar", "TAR Archive", "application/x-tar"],
  ["exe", "Windows Executable", "application/x-msdownload application/x-msdos-program application/vnd.microsoft.portable-executable"],
  ["msi", "Windows Installer", "application/x-msi application/x-windows-installer"],
  ["pdf", "PDF Document", "application/pdf"],
  ["txt", "Plain Text", "text/plain"],
  ["html htm", "HTML Document", "text/html"],
  ["csv", "CSV Document", "text/csv"],
  ["json", "JSON Document", "application/json"],
  ["mp4", "MP4 Video", "video/mp4"],
  ["mp3", "MP3 Audio", "audio/mpeg audio/mp3"],
  ["wav", "WAV Audio", "audio/wav audio/x-wav"],
  ["jpg jpeg", "JPEG Image", "image/jpeg"],
  ["png", "PNG Image", "image/png"],
  ["webp", "WebP Image", "image/webp"],
  ["gif", "GIF Image", "image/gif"],
];

export function fileType(extension: string, mime?: string | null, unknown = "Unknown") {
  const type = mime?.split(";")[0].trim().toLowerCase();
  if (type && !["application/octet-stream", "binary/octet-stream", "application/x-download"].includes(type)) {
    const match = formats.find(([, , types]) => types.split(" ").includes(type));
    if (match) return match[1];
    switch (type.split("/")[0]) {
      case "image": return "Image";
      case "audio": return "Audio";
      case "video": return "Video";
      case "text": return "Text document";
      default: return "Unknown";
    }
  }
  return formats.find(([names]) => names.split(" ").includes(extension.toLowerCase()))?.[1] ?? unknown;
}
