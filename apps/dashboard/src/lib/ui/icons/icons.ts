// SPDX-License-Identifier: AGPL-3.0-only
// Kubai line icons, outline variant, stroke width 2 on the 24 grid.
// Path data is taken from the Kubai Icons line set (icons-line/*.json, MIT).
// Only the icons this dashboard renders have a definition here; add one by
// copying the "2" weight "o" layers of its source file.

/** One stroked or filled shape of an icon. `solid` layers are the icon's dots. */
export type KubaiLayer = {
  key: string;
  d: string;
  solid?: boolean;
};

/** The hover effect the set defines for an icon, in the form CSS can play. */
export type KubaiHover = {
  /** `slide` moves the whole drawing, `draw` paints strokes on in order. */
  motion: 'slide-right' | 'slide-diagonal' | 'draw';
  /** Layers that draw on, in the order the strokes are written. */
  parts?: string[];
};

export type KubaiIcon = {
  layers: KubaiLayer[];
  hover: KubaiHover;
};

const set = {
  'chevron-right': {
    layers: [{ key: 'chev', d: 'M9.5 18L15.5 12L9.5 6' }],
    // fx keys x [1.6, -0.3]: the fold nudges onward, then springs back.
    hover: { motion: 'slide-right' },
  },
  code: {
    layers: [
      { key: 'left', d: 'M7.5 7L3 12L7.5 17' },
      { key: 'slash', d: 'M13 4L11 20' },
      { key: 'right', d: 'M16.5 7L21 12L16.5 17' },
    ],
    hover: { motion: 'draw', parts: ['left', 'slash', 'right'] },
  },
  download: {
    layers: [
      { key: 'tray', d: 'M4 14.25V17.25A2.75 2.75 0 0 0 6.75 20H17.25A2.75 2.75 0 0 0 20 17.25V14.25' },
      { key: 'shaft', d: 'M12 4L12 15.6' },
      { key: 'head', d: 'M7 10.6L12 15.6L17 10.6' },
    ],
    hover: { motion: 'draw', parts: ['shaft', 'head'] },
  },
  'key-round': {
    layers: [
      { key: 'bow', d: 'M9.5 9A5.5 5.5 0 1 1 20.5 9A5.5 5.5 0 1 1 9.5 9Z' },
      { key: 'hole', d: 'M14.15 8.25A1.6 1.6 0 1 1 17.35 8.25A1.6 1.6 0 1 1 14.15 8.25Z', solid: true },
      { key: 'shaft', d: 'M11.111 12.889L2.272 21.728M4.747 19.253L6.338 20.844M6.868 17.132L8.459 18.723' },
    ],
    // fx keys x [-0.8, 0] y [0.8, 0]: the whole key rocks down and left, then springs back.
    hover: { motion: 'slide-diagonal' },
  },
  'shield-check': {
    layers: [
      { key: 'shield', d: 'M5 6A3 3 0 0 1 8 3H16A3 3 0 0 1 19 6V11.5A9.946 9.946 0 0 1 12 21A9.946 9.946 0 0 1 5 11.5Z' },
      { key: 'check', d: 'M8.75 11.5L11 13.75L15.25 9.5' },
    ],
    hover: { motion: 'draw', parts: ['check'] },
  },
} satisfies Record<string, KubaiIcon>;

export type IconName = keyof typeof set;
export const icons: Record<IconName, KubaiIcon> = set;
