import { invoke } from '@tauri-apps/api/core';
import type { PromptOption } from './types';

export class PromptRepository {
    getAllPrompts(): Promise<PromptOption[]> {
        return invoke('get_prompts');
    }

    savePrompt(prompt: Omit<PromptOption, 'id'>, id?: number): Promise<number> {
        return invoke('save_prompt', { prompt, id });
    }

    deletePrompt(id: number): Promise<void> {
        return invoke('delete_prompt', { id });
    }
}
