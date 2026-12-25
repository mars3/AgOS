//! Сервисы, которые человек выбирает по имени. Адреса сервисов знает magpie, но пускает
//! к ним `egress`, поэтому узлы перечислены и здесь. Файл общий с экраном.

pub struct Vendor {
    /// Имя заготовки в magpie.
    pub id: &'static str,
    /// Так человек называет ИИ.
    pub name: &'static str,
    pub company: &'static str,
    pub host: &'static str,
    /// Где взять ключ.
    pub keys: &'static str,
}

const fn v(id: &'static str, name: &'static str, company: &'static str, host: &'static str, keys: &'static str) -> Vendor {
    Vendor { id, name, company, host, keys }
}

pub const VENDORS: &[Vendor] = &[
    v("openai", "ChatGPT", "OpenAI", "api.openai.com", "https://platform.openai.com/api-keys"),
    v("anthropic", "Claude", "Anthropic", "api.anthropic.com", "https://console.anthropic.com/settings/keys"),
    v("google", "Gemini", "Google", "generativelanguage.googleapis.com", "https://aistudio.google.com/apikey"),
    v("xai", "Grok", "xAI", "api.x.ai", "https://console.x.ai"),
    v("deepseek", "DeepSeek", "DeepSeek", "api.deepseek.com", "https://platform.deepseek.com/api_keys"),
    v("moonshot", "Kimi", "Moonshot AI", "api.moonshot.ai", "https://platform.kimi.ai/console/api-keys"),
    v("qwen", "Qwen", "Alibaba Cloud", "dashscope-intl.aliyuncs.com", "https://modelstudio.console.alibabacloud.com"),
    v("mistral", "Mistral", "Mistral AI", "api.mistral.ai", "https://console.mistral.ai/api-keys"),
    v("groq", "Groq", "Groq, открытые модели", "api.groq.com", "https://console.groq.com/keys"),
    v("openrouter", "OpenRouter", "Много моделей по одному ключу", "openrouter.ai", "https://openrouter.ai/keys"),
];

pub fn find(id: &str) -> Option<&'static Vendor> {
    VENDORS.iter().find(|v| v.id == id)
}
