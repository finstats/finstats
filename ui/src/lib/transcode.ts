import { humanize } from './format';
import { t } from './i18n';
import type { Transcode } from './types';

// Jellyfin's TranscodeReason values that the catalogues have words for.
const KNOWN = new Set([
  'ContainerNotSupported', 'VideoCodecNotSupported', 'AudioCodecNotSupported', 'SubtitleCodecNotSupported', 'AudioIsExternal',
  'SecondaryAudioNotSupported', 'VideoProfileNotSupported', 'VideoLevelNotSupported', 'VideoResolutionNotSupported',
  'VideoBitDepthNotSupported', 'VideoFramerateNotSupported', 'RefFramesNotSupported', 'AnamorphicVideoNotSupported',
  'InterlacedVideoNotSupported', 'AudioChannelsNotSupported', 'AudioProfileNotSupported', 'AudioSampleRateNotSupported',
  'AudioBitDepthNotSupported', 'ContainerBitrateExceedsLimit', 'VideoBitrateNotSupported', 'AudioBitrateNotSupported',
  'UnknownVideoStreamInfo', 'UnknownAudioStreamInfo', 'DirectPlayError', 'VideoRangeTypeNotSupported',
  'VideoCodecTagNotSupported', 'StreamCountExceedsLimit', 'VideoRotationNotSupported',
]);

/** What does the converting: "VAAPI", or software. */
export const encoderOf = ({ hw_accel }: Transcode): string =>
  (hw_accel && hw_accel !== 'none' ? hw_accel.toUpperCase() : t('widgets.media.software'));

/** "ContainerNotSupported" as "Container not supported", in the language in use. One Jellyfin adds later reads as its id,
 *  spaced out. */
export const transcodeReason = (id: string): string => (KNOWN.has(id) ? t(`pages.playback.reason.${id}`) : humanize(id));
