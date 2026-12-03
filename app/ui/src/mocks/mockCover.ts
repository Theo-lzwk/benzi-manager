import type { EditionId } from "../ipc";

const palettes = [
  ["#334254", "#b7d2d1", "#e9ba62"],
  ["#462c3e", "#e39381", "#ecd0a8"],
  ["#27443d", "#8fae81", "#e8d7ae"],
  ["#403554", "#b5a4d4", "#e8d6bb"],
  ["#47382f", "#dc9b67", "#f5d5a2"],
  ["#24374e", "#6ba8c5", "#c8e6e6"],
  ["#494129", "#bdb080", "#eee6c4"],
];

const standard = [
  "<circle cx='92' cy='110' r='61' fill='url(#tone)'/><path d='M0 202l49-57 34 26 44-57 53 54v88H0z' fill='currentColor' opacity='.67'/><path d='M0 219l69-55 34 31 77-21v82H0z' fill='#151b24' opacity='.6'/>",
  "<path d='M0 172 124 37l32 44L37 213z' fill='url(#tone)'/><path d='M71 62h68v120H71z' fill='none' stroke='currentColor' opacity='.8'/><circle cx='99' cy='123' r='28' fill='currentColor' opacity='.75'/>",
  "<path d='M44 215V96a46 46 0 0 1 92 0v119z' fill='url(#tone)'/><path d='M58 183l20-49 19 19 27-42 12 31v73H44Z' fill='#162025' opacity='.58'/><circle cx='111' cy='96' r='12' fill='currentColor'/>",
  "<path d='M-20 168 88 71l115 64v87L88 169-20 254z' fill='url(#tone)'/><circle cx='90' cy='123' r='62' fill='none' stroke='currentColor'/><circle cx='90' cy='123' r='43' fill='none' stroke='currentColor'/>",
  "<circle cx='91' cy='116' r='61' fill='currentColor' opacity='.35'/><circle cx='91' cy='116' r='50' fill='url(#tone)'/><path d='M37 158c23-46 63-98 103-85s-13 80-48 95c-20 9-51 14-55-10Z' fill='none' stroke='currentColor' stroke-width='2'/>",
];

export function previewCover(id: EditionId, rev: string): string {
  if (id % 23 === 0 && rev === "1") return "data:image/webp,";
  const [background, middle, foreground] = palettes[id % palettes.length];
  const number = String(id).padStart(5, "0");
  const artwork = standard[id % standard.length];
  const svg =
    "<svg xmlns='http://www.w3.org/2000/svg' width='180' height='256' viewBox='0 0 180 256'" +
    " color='" +
    foreground +
    "'>" +
    "<defs><linearGradient id='tone' x2='0' y2='1'><stop stop-color='" +
    foreground +
    "'/><stop offset='1' stop-color='" +
    middle +
    "'/></linearGradient>" +
    "<pattern id='grain' width='4' height='4' patternUnits='userSpaceOnUse'><path d='M0 0h1v1H0z' fill='white' opacity='.12'/></pattern></defs>" +
    "<path d='M0 0h180v256H0z' fill='" +
    background +
    "'/>" +
    artwork +
    "<path d='M0 0h180v256H0z' fill='url(#grain)'/><path d='M12 12h156v232H12z' fill='none' opacity='.6' stroke='currentColor'/>" +
    "<text x='23' y='41' fill='currentColor' font-size='13' font-family='sans-serif' letter-spacing='2'>サンプル作品</text>" +
    "<text x='23' y='228' fill='currentColor' font-size='12' font-family='monospace' letter-spacing='3'>" +
    number +
    "</text></svg>";
  return "data:image/svg+xml," + encodeURIComponent(svg);
}
