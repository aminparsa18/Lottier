// Types for `lottier` (crates/lottier-wasm/js/lottier.js). MIT licence.

/** Bytes as the loaders accept them. */
export type Bytes = Uint8Array | ArrayBuffer | ArrayBufferView;

/** Load limits by name; each defaults to Rust's `lottier::LoadOptions`. */
export interface Limits {
  inputBytes?: number;
  decompressedBytes?: number;
  archiveEntries?: number;
  imagePixels?: number;
  layers?: number;
  shapes?: number;
  keyframes?: number;
  pathPoints?: number;
  masks?: number;
  effects?: number;
  precompDepth?: number;
  precompInstances?: number;
  nestingDepth?: number;
  canvasSize?: number;
  repeaterCopies?: number;
  dashSegments?: number;
  gradientStops?: number;
  polystarPoints?: number;
  dashes?: number;
}

export interface LoadAnimationOptions {
  /** Provides an external image's bytes (PNG, JPEG or WebP), or null to leave it out. */
  resolveImage?: (dir: string, name: string) => Bytes | null | undefined | Promise<Bytes | null | undefined>;
  limits?: Limits;
}

/** Pixels outside it are as the previous frame left them. */
export interface DirtyRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Marker {
  name: string;
  /** First frame. */
  start: number;
  /** Length in frames. */
  duration: number;
}

/** Loads the WebAssembly module (by default `lottier_wasm_bg.wasm` beside the script). */
export function init(input?: RequestInfo | URL | Response | BufferSource | WebAssembly.Module | Promise<Response>): Promise<void>;
/** Loads the module from its bytes or a compiled module, synchronously. */
export function initSync(module: BufferSource | WebAssembly.Module): void;
export function version(): string;

/** Loads JSON, `.tgs` or a dotLottie archive's initial animation. Throws on a bad file. */
export function loadAnimation(data: Bytes, options?: LoadAnimationOptions): Promise<Animation>;
/** Reads a dotLottie archive. */
export function openDotLottie(data: Bytes, options?: { limits?: Limits }): DotLottieArchive;

export class DotLottieArchive {
  private constructor();
  /** The animations' ids, in manifest order. */
  readonly ids: string[];
  /** The id of the animation to show first. */
  readonly initialId: string;
  load(id: string): Animation;
  free(): void;
}

export class Animation {
  private constructor();
  readonly width: number;
  readonly height: number;
  readonly frameRate: number;
  readonly inPoint: number;
  readonly outPoint: number;
  readonly frameCount: number;
  readonly markers: Marker[];
  /** Features the file uses that Lottier cannot render. */
  readonly unsupported: string[];
  /** Recoverable problems in the file. */
  readonly warnings: string[];
  /**
   * Renders a frame; `pixels` views the module's memory (straight alpha unless `premultiplied`)
   * and is valid until the next render.
   */
  render(frame: number, width: number, height: number, options?: { premultiplied?: boolean }): {
    pixels: Uint8ClampedArray;
    dirty: DirtyRect;
  };
  /** Renders a frame as `ImageData` (browsers). */
  renderImageData(frame: number, width: number, height: number): { imageData: ImageData; dirty: DirtyRect };
  free(): void;
}
