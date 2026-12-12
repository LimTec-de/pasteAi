import { invoke } from '@tauri-apps/api/core';

export interface LocalSttStatus {
    installed: boolean;
    downloading: boolean;
    phase: string;
    loaded: boolean;
    bytes: number;
    total: number;
    message: string;
}

export async function getLocalSttStatus(): Promise<LocalSttStatus> {
    return invoke<LocalSttStatus>('local_stt_status');
}

export async function installLocalStt(): Promise<void> {
    await invoke('local_stt_install');
}
