export type ProviderId = 'pasteai' | 'openai' | 'local' | 'apple';

export type DictateOutputMode = 'insert' | 'clipboard';

export type ManagedWindowId = 'dashboard' | 'prompt' | 'status' | 'answer' | 'dictate';

export type DashboardSection = 'welcome' | 'text' | 'general' | 'providers' | 'dictation' | 'prompts' | 'shell' | 'about';

export interface AppSettings {
    llmType: ProviderId;
    hasOpenaiKey: boolean;
    hasServerKey: boolean;
    serverUrl: string;
    defaultPromptId: number | null;
    askEveryTime: boolean;
    showStart: boolean;
    improveHtml: boolean;
    dictateShortcut: string;
    dictationProvider: ProviderId;
    dictateLanguages: string[];
    dictateDownloadedLanguages: string[];
    dictateMicrophoneId: string;
    dictateOutputMode: DictateOutputMode;
    dictatePromptId: number | null;
    dictateVocabulary: string[];
    dictateReplacements: DictateReplacement[];
}

export interface DictateReplacement {
    id: string;
    from: string;
    to: string;
}

export interface DictionaryLearnPair {
    from: string;
    to: string;
}

export interface SpeechLanguage {
    code: string;
    label: string;
}

export interface SpeechLanguageCatalog {
    languages: SpeechLanguage[];
    maxActiveLanguages: number;
}

export function languageDisplayName(code: string): string {
    try {
        return new Intl.DisplayNames(['en'], { type: 'language' }).of(code) ?? code;
    } catch {
        return code;
    }
}

export type PromptOutputMode = 'clipboard' | 'window';

export interface PromptOption {
    id: number;
    title: string;
    prompt: string;
    identifier: string;
    outputMode: PromptOutputMode;
    askForContext: boolean;
}

export interface PromptChoice {
    prompt: PromptOption;
    extraInstruction: string;
}

export type StatusType = 'error' | 'ok' | 'working' | 'info';

export interface StatusAction {
    id: 'add' | 'skip';
    label: string;
}

export interface StatusDisplayPayload {
    message: string;
    type: StatusType;
    autohide?: boolean;
    cancelLabel?: string;
    cancellable?: boolean;
    detail?: string;
    retryRecordingId?: number | null;
    pairs?: DictionaryLearnPair[];
    actions?: StatusAction[];
}
