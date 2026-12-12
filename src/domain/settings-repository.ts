import { invoke } from '@tauri-apps/api/core';
import type { AppSettings } from './types';

export class SettingsRepository {
    getAll(): Promise<AppSettings> {
        return invoke('get_settings');
    }

    update(values: Partial<AppSettings>): Promise<void> {
        return invoke('update_settings', { values });
    }

    saveOpenaiKey(key: string): Promise<void> {
        return invoke('save_openai_key', { key });
    }

    saveServer(url: string, key: string): Promise<void> {
        return invoke('save_server', { url, key });
    }
}
