import { invoke } from '@tauri-apps/api/core';

export interface LocalLlmStatus {
    installed: boolean;
    downloading: boolean;
    phase: string;
    loaded: boolean;
    bytes: number;
    total: number;
    message: string;
}

export async function getLocalLlmStatus(): Promise<LocalLlmStatus> {
    return invoke<LocalLlmStatus>('local_llm_status');
}

export async function installLocalLlm(): Promise<void> {
    await invoke('local_llm_install');
}
