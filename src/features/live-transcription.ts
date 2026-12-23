const TARGET_SAMPLE_RATE = 24000;
const WORKLET_SOURCE = `
class PcmProcessor extends AudioWorkletProcessor {
    process(inputs) {
        const channel = inputs[0]?.[0];
        if (channel && channel.length > 0) {
            this.port.postMessage(channel.slice());
        }
        return true;
    }
}
registerProcessor('pcm-processor', PcmProcessor);
`;

async function addPcmWorklet(audioContext: AudioContext): Promise<void> {
    const blob = new Blob([WORKLET_SOURCE], { type: 'application/javascript' });
    const workletUrl = URL.createObjectURL(blob);
    try {
        await audioContext.audioWorklet.addModule(workletUrl);
    } finally {
        URL.revokeObjectURL(workletUrl);
    }
}

// A running AudioContext keeps the output device open and blocks idle sleep, so it only runs while recording.
class DictateAudioGraph {
    private context: AudioContext | null = null;
    private workletReady: Promise<void> | null = null;
    private users = 0;
    private transition: Promise<void> = Promise.resolve();

    async prewarm(): Promise<void> {
        const context = await this.load();
        if (this.users === 0) {
            await this.setRunning(context, false);
        }
    }

    async acquire(): Promise<AudioContext> {
        const context = await this.load();
        this.users += 1;
        try {
            await this.setRunning(context, true);
        } catch (error) {
            this.release();
            throw error;
        }

        return context;
    }

    release(): void {
        this.users -= 1;
        if (this.users === 0 && this.context) {
            void this.setRunning(this.context, false);
        }
    }

    private async load(): Promise<AudioContext> {
        if (!this.context || this.context.state === 'closed') {
            this.context = new AudioContext();
            this.workletReady = addPcmWorklet(this.context);
        }

        const context = this.context;
        try {
            await this.workletReady;
        } catch (error) {
            if (context.state !== 'closed') {
                void context.close();
            }
            if (this.context === context) {
                this.context = null;
                this.workletReady = null;
            }
            throw error;
        }

        return context;
    }

    private setRunning(context: AudioContext, running: boolean): Promise<void> {
        this.transition = this.transition
            .catch(() => undefined)
            .then(() => (running ? context.resume() : context.suspend()));
        return this.transition;
    }
}

export const dictateAudioGraph = new DictateAudioGraph();

export class MicrophoneCapture {
    savedMicrophoneMissing = false;
    private stream: MediaStream | null = null;
    private audioContext: AudioContext | null = null;
    private workletNode: AudioWorkletNode | null = null;
    private sourceNode: MediaStreamAudioSourceNode | null = null;
    private analyser: AnalyserNode | null = null;
    private muteNode: GainNode | null = null;
    private levelFrame = 0;
    private closed = false;
    private capturing = false;
    private resolveCapturing: (() => void) | null = null;
    private frame = new Float32Array(0);
    private used = 0;
    private sampleRate = 0;
    private pending = Promise.resolve();

    constructor(
        private readonly remote: boolean,
        private readonly onLevel: (level: number) => void,
        private readonly send: (pcm: Uint8Array, rate: number) => Promise<void>,
        private readonly onError: (error: unknown) => void
    ) {}

    async start(microphoneId?: string): Promise<void> {
        const audio: MediaTrackConstraints = {
            echoCancellation: true,
            noiseSuppression: true,
            channelCount: 1
        };
        if (microphoneId) {
            audio.deviceId = { exact: microphoneId };
        }

        try {
            this.stream = await navigator.mediaDevices.getUserMedia({ audio });
        } catch (error) {
            // Only deviceId is mandatory, so the saved microphone is not connected.
            if (!microphoneId || !(error instanceof Error) || error.name !== 'OverconstrainedError') {
                throw error;
            }
            this.savedMicrophoneMissing = true;
            delete audio.deviceId;
            this.stream = await navigator.mediaDevices.getUserMedia({ audio });
        }
        if (this.closed) {
            this.stream.getTracks().forEach((track) => track.stop());
            this.stream = null;
            return;
        }
        const audioContext = await dictateAudioGraph.acquire();
        if (this.closed) {
            dictateAudioGraph.release();
            return;
        }

        this.audioContext = audioContext;
        this.sampleRate = audioContext.sampleRate;
        this.frame = new Float32Array(Math.round(this.sampleRate / 10));

        const capturing = new Promise<void>((resolve) => {
            this.resolveCapturing = resolve;
        });
        const source = audioContext.createMediaStreamSource(this.stream);
        const analyser = audioContext.createAnalyser();
        analyser.fftSize = 512;
        const worklet = new AudioWorkletNode(audioContext, 'pcm-processor');
        worklet.port.onmessage = (event) => {
            if (this.closed) {
                return;
            }

            const input = event.data as Float32Array;
            if (!this.capturing) {
                if (!hasSignal(input)) {
                    return;
                }
                this.capturing = true;
                this.resolveCapturing?.();
            }

            // Group worklet blocks into 100 ms before resampling and sending to Rust.
            let offset = 0;
            while (offset < input.length) {
                const count = Math.min(input.length - offset, this.frame.length - this.used);
                this.frame.set(input.subarray(offset, offset + count), this.used);
                this.used += count;
                offset += count;
                if (this.used === this.frame.length) {
                    this.flush();
                }
            }
        };

        const mute = audioContext.createGain();
        mute.gain.value = 0;
        source.connect(analyser);
        source.connect(worklet);
        worklet.connect(mute);
        mute.connect(audioContext.destination);
        this.sourceNode = source;
        this.analyser = analyser;
        this.workletNode = worklet;
        this.muteNode = mute;
        this.pumpLevel();
        await capturing;
    }

    private flush(): void {
        if (this.used === 0) {
            return;
        }

        const rate = this.remote ? TARGET_SAMPLE_RATE : this.sampleRate;
        const samples = this.frame.subarray(0, this.used);
        const count = this.remote ? Math.max(1, Math.round((this.used / this.frame.length) * (rate / 10))) : this.used;
        const pcm = floatToPcm16Le(resample(samples, count));
        this.used = 0;
        // Acknowledge each IPC call before the next so the last packet cannot
        // arrive after the commit, even when the main thread is busy.
        this.pending = this.pending.then(() => this.send(pcm, rate)).catch(this.onError);
    }

    async finish(): Promise<void> {
        this.stop();
        this.flush();
        await this.pending;
    }

    stop(): void {
        this.closed = true;
        this.resolveCapturing?.();
        if (this.levelFrame !== 0) {
            cancelAnimationFrame(this.levelFrame);
            this.levelFrame = 0;
        }

        this.workletNode?.port.close();
        this.workletNode?.disconnect();
        this.sourceNode?.disconnect();
        this.analyser?.disconnect();
        this.muteNode?.disconnect();
        this.workletNode = null;
        this.sourceNode = null;
        this.analyser = null;
        this.muteNode = null;
        if (this.audioContext) {
            dictateAudioGraph.release();
            this.audioContext = null;
        }
        this.stream?.getTracks().forEach((track) => track.stop());
        this.stream = null;
    }

    private pumpLevel(): void {
        const analyser = this.analyser;
        if (!analyser || this.closed) {
            return;
        }

        const data = new Uint8Array(analyser.fftSize);
        analyser.getByteTimeDomainData(data);
        let sum = 0;
        for (const sample of data) {
            const centered = (sample - 128) / 128;
            sum += centered * centered;
        }
        this.onLevel(Math.min(1, Math.sqrt(sum / data.length) * 4));
        this.levelFrame = requestAnimationFrame(() => this.pumpLevel());
    }
}

// WebKit feeds exact zeros until the capture device delivers samples; getUserMedia resolves before that.
function hasSignal(samples: Float32Array): boolean {
    return samples.some((sample) => sample !== 0);
}

function resample(input: Float32Array, outLength: number): Float32Array {
    if (input.length === outLength) {
        return input;
    }

    const ratio = input.length / outLength;
    const output = new Float32Array(outLength);

    for (let index = 0; index < outLength; index += 1) {
        const source = index * ratio;
        const left = Math.floor(source);
        const fraction = source - left;
        const a = input[left] ?? 0;
        const b = input[left + 1] ?? a;
        output[index] = a + ((b - a) * fraction);
    }

    return output;
}

function floatToPcm16Le(samples: Float32Array): Uint8Array {
    const bytes = new Uint8Array(samples.length * 2);
    const view = new DataView(bytes.buffer);
    for (let index = 0; index < samples.length; index += 1) {
        const clipped = Math.max(-1, Math.min(1, samples[index] ?? 0));
        view.setInt16(index * 2, clipped < 0 ? clipped * 0x8000 : clipped * 0x7fff, true);
    }

    return bytes;
}
