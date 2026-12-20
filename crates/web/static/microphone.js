class Microphone extends AudioWorkletProcessor {
  constructor() {
    super();
    this.heard = new Float32Array(2048);
    this.length = 0;
  }

  process(inputs) {
    const channels = inputs[0];
    const frames = channels.length > 0 ? channels[0].length : 0;
    for (let frame = 0; frame < frames; frame++) {
      let sum = 0;
      for (const channel of channels) sum += channel[frame];
      this.heard[this.length++] = sum / channels.length;
      if (this.length === this.heard.length) {
        this.port.postMessage(this.heard, [this.heard.buffer]);
        this.heard = new Float32Array(2048);
        this.length = 0;
      }
    }
    return true;
  }
}

registerProcessor("tcode-microphone", Microphone);
