import React, {useMemo} from 'react';
import {
  AbsoluteFill,
  OffthreadVideo,
  interpolate,
  spring,
  staticFile,
  useCurrentFrame,
  useVideoConfig,
} from 'remotion';

export type CaptionWord = {text: string; start: number; end: number};
export type CaptionStyle = 'pop' | 'karaoke' | 'beast' | 'minimal' | 'none';
export type LowerThird = {name: string; role: string; fromSec: number; toSec: number} | null;
// scale defensive: backend normalises to required, but tolerate legacy shapes.
export type ZoomSegment = {fromSec?: number; toSec?: number; start?: number; end?: number; scale?: number};
export type Callout = {text: string; fromSec?: number; toSec?: number; start?: number; end?: number; x?: number; y?: number; color?: string};
export type ShakeSegment = {fromSec?: number; toSec?: number; start?: number; end?: number; intensity?: number};

export type DesignVideoProps = {
  sourceSrc: string | null;
  width?: number;
  height?: number;
  durationInFrames?: number;
  durationInSeconds: number;
  hookTitle: string;
  hookUntilSec: number;
  accentColor: string;
  titleColor: string;
  captionStyle: CaptionStyle;
  captions: CaptionWord[];
  lowerThird: LowerThird;
  zoomSegments: ZoomSegment[];
  backgroundColor: string;
  trimStartSec?: number | null;
  trimEndSec?: number | null;
  callouts?: Callout[];
  shakeSegments?: ShakeSegment[];
};

export const defaultDesignVideoProps: DesignVideoProps = {
  sourceSrc: null,
  durationInSeconds: 10,
  hookTitle: '',
  hookUntilSec: 0,
  accentColor: '#FFD400',
  titleColor: '#FFFFFF',
  captionStyle: 'pop',
  captions: [],
  lowerThird: null,
  zoomSegments: [],
  backgroundColor: '#000000',
  trimStartSec: null,
  trimEndSec: null,
  callouts: [],
  shakeSegments: [],
};

const FONT = 'Arial, Helvetica, sans-serif';

type Chunk = CaptionWord[];

function chunkCaptions(captions: CaptionWord[]): Chunk[] {
  const chunks: Chunk[] = [];
  let current: CaptionWord[] = [];
  for (const cap of captions || []) {
    if (current.length > 0) {
      const prev = current[current.length - 1];
      const gap = cap.start - prev.end;
      const prevEndsSentence = /[.!?,;:…]$/.test(prev.text.trim());
      if (gap > 0.35 || prevEndsSentence || current.length >= 4) {
        chunks.push(current);
        current = [];
      }
    }
    current.push(cap);
    // Flush once we reach max chunk size.
    if (current.length >= 4) {
      chunks.push(current);
      current = [];
    }
  }
  if (current.length) chunks.push(current);
  return chunks;
}

function zoomScaleAt(currentSec: number, fps: number, segments: ZoomSegment[]): number {
  // Seconds-based (trim offset applied by caller via currentSec).
  const frame = Math.round(currentSec * fps);
  let scale = 1;
  for (const seg of segments || []) {
    const fromSec = seg.fromSec ?? seg.start ?? 0;
    const toSec = seg.toSec ?? seg.end ?? 0;
    const segScale = seg.scale ?? 1.15;
    const from = Math.round(fromSec * fps);
    const to = Math.round(toSec * fps);
    if (frame < from) continue;
    if (frame >= to) {
      // After segment ends, reset (unless a later segment applies).
      scale = 1;
      continue;
    }
    // Inside segment: 8-frame ramp in, hold, 8-frame ramp out.
    let s = interpolate(frame, [from, from + 8], [1, segScale], {
      extrapolateLeft: 'clamp',
      extrapolateRight: 'clamp',
    });
    if (frame > to - 8) {
      s = interpolate(frame, [to - 8, to], [segScale, 1], {
        extrapolateLeft: 'clamp',
        extrapolateRight: 'clamp',
      });
    }
    scale = s;
  }
  return scale;
}

const clamp01 = (v: number) => interpolate(v, [0, 1], [0, 1], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp'});

export const DesignVideo: React.FC<DesignVideoProps> = (props) => {
  const frame = useCurrentFrame();
  const {fps, width, height} = useVideoConfig();
  const {
    sourceSrc,
    hookTitle,
    hookUntilSec,
    accentColor,
    titleColor,
    captionStyle,
    captions,
    lowerThird,
    zoomSegments,
    backgroundColor,
    trimStartSec,
    trimEndSec,
    callouts,
    shakeSegments,
  } = {...defaultDesignVideoProps, ...props};
  const trimStart = trimStartSec || 0;
  // Timings (captions/lowerThird/zoom/callouts/shake) are in SOURCE coords;
  // the composition clock starts at 0, so offset by trimStart.
  const currentSec = trimStart + frame / fps;
  const unit = width / 720; // scale type/layout off the 720-wide design width

  const resolvedSrc = sourceSrc
    ? sourceSrc.startsWith('http://') || sourceSrc.startsWith('https://') || sourceSrc.startsWith('/')
      ? sourceSrc
      : staticFile(sourceSrc)
    : null;

  const zoom = zoomScaleAt(currentSec, fps, zoomSegments || []);

  // --- Hook title ---
  const hookFrom = 5;
  const hookUntilFrame = Math.round((hookUntilSec || 0) * fps);
  const hookSpring = spring({frame: frame - hookFrom, fps, config: {damping: 100, stiffness: 200, mass: 0.5}});
  const hookInOpacity = clamp01(hookSpring);
  const hookOutStart = Math.max(hookFrom, hookUntilFrame - 10);
  const hookOpacity = hookUntilSec > 0
    ? interpolate(frame, [hookOutStart, hookUntilFrame], [hookInOpacity, 0], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp'})
    : 0;
  const hookTranslateY = interpolate(hookSpring, [0, 1], [30 * unit, 0], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp'})
    + interpolate(frame, [hookOutStart, hookUntilFrame], [0, -30 * unit], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp'});
  const showHook = Boolean(hookTitle) && hookUntilSec > 0 && frame >= hookFrom && frame < hookUntilFrame;

  // --- Captions ---
  const chunks = useMemo(() => chunkCaptions(captions || []), [captions]);
  const activeChunk = chunks.find((c) => currentSec >= c[0].start && currentSec < c[c.length - 1].end);

  // --- Lower third ---
  let ltVisible = false;
  let ltTranslateX = 0;
  let ltOpacity = 0;
  if (lowerThird) {
    const ltFromSec = lowerThird.fromSec ?? 0;
    const ltToSec = lowerThird.toSec ?? 0;
    const fromF = Math.round(ltFromSec * fps);
    const toF = Math.round(ltToSec * fps);
    const ltFrame = Math.round(currentSec * fps);
    if (ltFrame >= fromF && ltFrame < toF) {
      ltVisible = true;
      const inP = spring({frame: ltFrame - fromF, fps, config: {damping: 100, stiffness: 180, mass: 0.6}});
      const outP = interpolate(ltFrame, [toF - 10, toF], [1, 0], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp'});
      const p = Math.min(inP, outP);
      ltOpacity = clamp01(p);
      ltTranslateX = interpolate(p, [0, 1], [-60 * unit, 0], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp'});
    }
  }

  const captionFontSize = (captionStyle === 'minimal' ? 30 : captionStyle === 'beast' ? 56 : 48) * unit;

  // --- Shake (applied to outermost content wrapper) ---
  let shakeDx = 0;
  let shakeDy = 0;
  for (const seg of shakeSegments || []) {
    const fromSec = seg.fromSec ?? seg.start ?? 0;
    const toSec = seg.toSec ?? seg.end ?? 0;
    if (currentSec >= fromSec && currentSec < toSec) {
      const intensityPx = (seg.intensity ?? 6) * unit;
      shakeDx = Math.sin(frame * 1.7) * intensityPx;
      shakeDy = Math.cos(frame * 2.3) * intensityPx;
      break;
    }
  }

  // --- Callouts (source-coord timings) ---
  const activeCallouts = (callouts || []).filter((c) => {
    const fromSec = c.fromSec ?? c.start ?? 0;
    const toSec = c.toSec ?? c.end ?? 0;
    return Boolean(c.text) && currentSec >= fromSec && currentSec < toSec;
  });

  return (
    <AbsoluteFill style={{backgroundColor: backgroundColor || '#000000', fontFamily: FONT, overflow: 'hidden'}}>
      <div
        style={{
          position: 'absolute',
          top: 0,
          left: 0,
          right: 0,
          bottom: 0,
          transform: `translate(${shakeDx}px, ${shakeDy}px)`,
        }}
      >
      {/* Source video / colored background */}
      <AbsoluteFill style={{transform: `scale(${zoom})`}}>
        {resolvedSrc ? (
          <OffthreadVideo
            src={resolvedSrc}
            style={{width: '100%', height: '100%', objectFit: 'cover'}}
            trimBefore={trimStart > 0 ? Math.round(trimStart * fps) : undefined}
            trimAfter={trimEndSec ? Math.round(trimEndSec * fps) : undefined}
          />
        ) : null}
      </AbsoluteFill>

      {/* Hook title */}
      {showHook ? (
        <div
          style={{
            position: 'absolute',
            top: '8%',
            left: 0,
            right: 0,
            display: 'flex',
            justifyContent: 'center',
            padding: `0 ${32 * unit}px`,
            opacity: hookOpacity,
            transform: `translateY(${hookTranslateY}px) scale(${interpolate(hookSpring, [0, 1], [0.85, 1], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp'})})`,
          }}
        >
          <div
            style={{
              color: titleColor || '#FFFFFF',
              fontSize: 64 * unit,
              fontWeight: 900,
              lineHeight: 1.1,
              textAlign: 'center',
              textShadow: '0 4px 24px rgba(0,0,0,0.55)',
              textTransform: 'uppercase',
            }}
          >
            {hookTitle}
          </div>
        </div>
      ) : null}

      {/* Captions — bottom-center safe area, above bottom 18%; right offset
          keeps words clear of portrait (TikTok) side buttons. */}
      {captionStyle !== 'none' && activeChunk ? (
        <div
          style={{
            position: 'absolute',
            left: '4%',
            right: '12%',
            bottom: `${Math.round(height * 0.18)}px`,
            display: 'flex',
            justifyContent: 'center',
            padding: 0,
          }}
        >
          <div
            style={{
              display: 'flex',
              flexWrap: 'wrap',
              justifyContent: 'center',
              alignItems: 'baseline',
              gap: `${10 * unit}px`,
              maxWidth: 'none',
              textAlign: 'center',
              ...(captionStyle === 'pop'
                ? {backgroundColor: 'rgba(0,0,0,0.45)', borderRadius: 16 * unit, padding: `${10 * unit}px ${18 * unit}px`}
                : {}),
            }}
          >
            {activeChunk.map((word, i) => {
              const isActive = currentSec >= word.start && currentSec < word.end;
              const isPast = currentSec >= word.end;
              let scale = 1;
              let color = '#FFFFFF';
              let opacity = 1;

              if (captionStyle === 'pop') {
                const s = spring({frame: Math.round((currentSec - word.start) * fps), fps, config: {damping: 12, stiffness: 220, mass: 0.5}});
                scale = isActive ? 1 + 0.25 * clamp01(s) : 1;
                color = isActive ? accentColor : '#FFFFFF';
                opacity = isPast ? 0.85 : 1;
              } else if (captionStyle === 'karaoke') {
                color = isActive ? accentColor : '#FFFFFF';
                opacity = isPast ? 1 : isActive ? 1 : 0.55;
                scale = isActive ? 1.08 : 1;
              } else if (captionStyle === 'beast') {
                color = '#FFFFFF';
                opacity = 1;
                scale = isActive ? 1.12 : 1;
              } else {
                // minimal
                color = '#FFFFFF';
                opacity = isPast || isActive ? 1 : 0.7;
              }

              return (
                <span
                  key={`${i}-${word.start}-${word.text}`}
                  style={{
                    display: 'inline-block',
                    fontSize: captionFontSize,
                    fontWeight: captionStyle === 'minimal' ? 600 : 900,
                    lineHeight: 1.15,
                    textTransform: captionStyle === 'beast' ? 'uppercase' : 'none',
                    color,
                    opacity,
                    transform: `scale(${scale})`,
                    textShadow:
                      captionStyle === 'beast'
                        ? `-${2 * unit}px -${2 * unit}px 0 #000, ${2 * unit}px -${2 * unit}px 0 #000, -${2 * unit}px ${2 * unit}px 0 #000, ${2 * unit}px ${2 * unit}px 0 #000, 0 ${6 * unit}px 18px rgba(0,0,0,0.6)`
                        : captionStyle === 'minimal'
                          ? '0 2px 8px rgba(0,0,0,0.6)'
                          : '0 3px 12px rgba(0,0,0,0.55)',
                    WebkitTextStroke: captionStyle === 'beast' ? `${2 * unit}px #000` : undefined,
                    paintOrder: captionStyle === 'beast' ? 'stroke fill' : undefined,
                  }}
                >
                  {word.text}
                </span>
              );
            })}
          </div>
        </div>
      ) : null}

      {/* Lower third */}
      {ltVisible && lowerThird ? (
        <div
          style={{
            position: 'absolute',
            left: `${36 * unit}px`,
            bottom: `${Math.round(height * 0.30)}px`,
            opacity: ltOpacity,
            transform: `translateX(${ltTranslateX}px)`,
            display: 'flex',
            alignItems: 'stretch',
            backgroundColor: 'rgba(0,0,0,0.55)',
            borderRadius: 10 * unit,
            overflow: 'hidden',
          }}
        >
          <div style={{width: 8 * unit, backgroundColor: accentColor}} />
          <div style={{padding: `${12 * unit}px ${20 * unit}px`}}>
            <div style={{color: '#FFFFFF', fontSize: 34 * unit, fontWeight: 800, lineHeight: 1.15}}>{lowerThird.name}</div>
            {lowerThird.role ? (
              <div style={{color: 'rgba(255,255,255,0.7)', fontSize: 24 * unit, fontWeight: 600, lineHeight: 1.2}}>{lowerThird.role}</div>
            ) : null}
          </div>
        </div>
      ) : null}

      {/* Callouts */}
      {activeCallouts.map((c, i) => {
        const fromSec = c.fromSec ?? c.start ?? 0;
        const x = c.x ?? 0.5;
        const y = c.y ?? 0.5;
        const scaleIn = spring({
          frame: Math.round(currentSec * fps) - Math.round(fromSec * fps),
          fps,
          config: {damping: 100, stiffness: 180, mass: 0.6},
        });
        return (
          <div
            key={`${i}-${c.text}`}
            style={{
              position: 'absolute',
              left: `${x * 100}%`,
              top: `${y * 100}%`,
              transform: `translate(-50%, -50%) scale(${interpolate(clamp01(scaleIn), [0, 1], [0.85, 1], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp'})})`,
              opacity: clamp01(scaleIn),
              backgroundColor: 'rgba(0,0,0,0.6)',
              border: `${2 * unit}px solid ${c.color || accentColor}`,
              borderRadius: 12 * unit,
              padding: `${10 * unit}px ${18 * unit}px`,
              maxWidth: '70%',
              textAlign: 'center',
              color: '#FFFFFF',
              fontSize: 28 * unit,
              fontWeight: 800,
              lineHeight: 1.2,
            }}
          >
            {c.text}
          </div>
        );
      })}
      </div>
    </AbsoluteFill>
  );
};
