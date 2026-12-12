declare module 'gifenc/dist/gifenc.esm.js' {
  export function GIFEncoder(): {
    writeFrame(
      pixels: Uint8Array,
      width: number,
      height: number,
      options: {
        palette: number[][];
        transparent: boolean;
        transparentIndex: number;
        delay: number;
        dispose: number;
        repeat: number;
      },
    ): void;
    finish(): void;
    bytes(): Uint8Array<ArrayBuffer>;
  };
}
