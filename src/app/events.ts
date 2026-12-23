import type {
    DashboardSection,
    ManagedWindowId,
    PromptOption
} from '../domain/types';

export const APP_EVENTS = {
    WINDOW_READY: 'app:window-ready',
    DASHBOARD_OPEN: 'dashboard:open',
    PROMPT_OPEN: 'prompt:open',
    PROMPT_SELECTED: 'prompt:selected',
    PROMPT_CANCELLED: 'prompt:cancelled',
    STATUS_SHOW: 'status:show',
    STATUS_HIDE: 'status:hide',
    ANSWER_SHOW: 'answer:show',
    SETTINGS_CHANGED: 'settings:changed',
    PROMPTS_CHANGED: 'prompts:changed',
    DICTATE_OPEN: 'dictate:open',
    DICTATE_READY: 'dictate:ready',
    DICTATE_HIDE: 'dictate:hide',
    DICTATE_LATCH: 'dictate:latch',
    DICTATE_FINISH: 'dictate:finish',
    DICTATE_DONE: 'dictate:done',
    DICTATE_COMMIT: 'dictate:commit',
    DICTATE_CANCEL: 'dictate:cancel',
    DICTATE_RETRY: 'dictate:retry',
    DICTATE_IMPROVE: 'dictate:improve',
    DICTATE_SUCCESS: 'dictate:success',
    STATUS_ACTION: 'status:action'
} as const;

export interface WindowReadyPayload {
    windowId: ManagedWindowId;
}

export interface DashboardOpenPayload {
    section: DashboardSection;
}

export type PromptPickerMode = 'full' | 'extra';

export interface PromptOpenPayload {
    mode: PromptPickerMode;
    prompts: PromptOption[];
    defaultPromptId: number | null;
    preselected?: PromptOption;
}

export interface AnswerDisplayPayload {
    text: string;
}

export interface StatusActionPayload {
    action: 'add' | 'skip' | 'cancel' | 'retry';
}
