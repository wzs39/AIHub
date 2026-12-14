function normalizeLanguageTag(language) {
    return language.toLowerCase().replace(/_/g, "-");
}
function isTraditionalChineseLanguage(normalizedLanguage) {
    return normalizedLanguage === "zh-tw" || normalizedLanguage.startsWith("zh-hant") || normalizedLanguage.startsWith("zh-hk") || normalizedLanguage.startsWith("zh-mo");
}
export function formatSessionUsageCount(value) {
    return Math.max(0, value || 0).toLocaleString();
}
export function formatSessionUsageTokensShort(value, lang, compactDecimals = 1) {
    if (!Number.isFinite(value) || value <= 0) return "0";
    const decimals = compactDecimals;
    const normalizedLang = normalizeLanguageTag(lang);
    if (isTraditionalChineseLanguage(normalizedLang)) {
        if (value >= 1e8) return `${(value / 1e8).toFixed(2)} 億`;
        if (value >= 1e4) return `${(value / 1e4).toFixed(decimals)} 萬`;
        return value.toLocaleString("zh-TW");
    }
    if (normalizedLang.startsWith("zh") || normalizedLang.startsWith("ja")) {
        if (value >= 1e8) return `${(value / 1e8).toFixed(2)} 亿`;
        if (value >= 1e4) return `${(value / 1e4).toFixed(decimals)} 万`;
        return value.toLocaleString();
    }
    if (value >= 1e9) return `${(value / 1e9).toFixed(2)}B`;
    if (value >= 1e6) return `${(value / 1e6).toFixed(2)}M`;
    if (value >= 1e3) return `${(value / 1e3).toFixed(decimals)}K`;
    return value.toLocaleString();
}
