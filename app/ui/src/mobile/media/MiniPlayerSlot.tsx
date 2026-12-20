import { createContext, useState, useContext, type ReactNode } from "react";
export type AudioTrackPreview = { title: string; coverUrl: string };
export const MediaPlayerContext = createContext<{
  activeTrack: AudioTrackPreview | null;
  playing: boolean;
  setActiveTrack: (track: AudioTrackPreview | null) => void;
  setPlaying: (playing: boolean) => void;
} | null>(null);
export function MediaPlayerProvider({ children }: { children: ReactNode }) {
  const [activeTrack, setActiveTrack] = useState<AudioTrackPreview | null>(
    null,
  );
  const [playing, setPlaying] = useState(false);
  return (
    <MediaPlayerContext.Provider
      value={{ activeTrack, setActiveTrack, playing, setPlaying }}
    >
      {children}
    </MediaPlayerContext.Provider>
  );
}
export function MiniPlayerSlot() {
  const { activeTrack, playing, setActiveTrack, setPlaying } =
    useContext(MediaPlayerContext)!;
  return (
    <div data-slot="mini-player" style={{ height: activeTrack ? 60 : 0 }}>
      {activeTrack && (
        <>
          <img alt="" width="44" height="44" src={activeTrack.coverUrl} />
          <strong>{activeTrack.title}</strong>
          <button onClick={() => setPlaying(!playing)}>
            {playing ? "暂停" : "播放"}
          </button>
          <button
            onClick={() => {
              setPlaying(false);
              setActiveTrack(null);
            }}
          >
            关闭
          </button>
        </>
      )}
    </div>
  );
}
