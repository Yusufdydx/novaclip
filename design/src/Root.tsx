import React from 'react';
import {Composition, CalculateMetadataFunction} from 'remotion';
import {DesignVideo, DesignVideoProps, defaultDesignVideoProps} from './DesignVideo';

const calculateMetadata: CalculateMetadataFunction<DesignVideoProps> = ({props}) => {
  const p = props as DesignVideoProps & {width?: number; height?: number; durationInFrames?: number};
  const fps = 30;
  const durationInFrames =
    p.durationInFrames ??
    Math.max(1, Math.round((p.durationInSeconds ?? defaultDesignVideoProps.durationInSeconds) * fps));
  return {
    durationInFrames,
    width: p.width ?? 720,
    height: p.height ?? 1280,
    fps,
    defaultProps: {...defaultDesignVideoProps, ...p},
  };
};

export const RemotionRoot: React.FC = () => {
  return (
    <Composition
      id="DesignVideo"
      component={DesignVideo}
      durationInFrames={300}
      fps={30}
      width={720}
      height={1280}
      defaultProps={defaultDesignVideoProps}
      calculateMetadata={calculateMetadata}
    />
  );
};
