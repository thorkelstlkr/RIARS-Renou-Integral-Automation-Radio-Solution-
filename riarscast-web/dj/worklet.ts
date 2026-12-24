/// Hands the sound of the mixer to the worker, in pieces of 1024 samples.

declare class AudioWorkletProcessor {
  readonly port: MessagePort;
}
declare function registerProcessor(name: string, processor: new () => AudioWorkletProcessor): void;

const PIECE = 1024;

class Capture extends AudioWorkletProcessor {
  private to: MessagePort | null = null;
  private left = new Float32Array(PIECE);
  private right = new Float32Array(PIECE);
  private filled = 0;

  constructor() {
    super();
    this.port.onmessage = (event: MessageEvent<MessagePort | null>) => {
      this.to = event.data;
    };
  }

  process(inputs: Float32Array[][]): boolean {
    const [left, right] = inputs[0] ?? [];
    // Nothing connected is silence: the server must hear that the DJ is still there.
    const length = left?.length ?? 128;
    if (left) {
      this.left.set(left, this.filled);
      this.right.set(right ?? left, this.filled);
    } else {
      this.left.fill(0, this.filled, this.filled + length);
      this.right.fill(0, this.filled, this.filled + length);
    }
    this.filled += length;
    if (this.filled >= PIECE) {
      this.to?.postMessage([this.left, this.right], [this.left.buffer, this.right.buffer]);
      // The worker owns those now.
      this.left = new Float32Array(PIECE);
      this.right = new Float32Array(PIECE);
      this.filled = 0;
    }
    return true;
  }
}

registerProcessor("capture", Capture);
