// src/modelLogos.js — resolves real official SVG brand logos (from /assets/models/*.svg)
// for AI models and providers across the composer, model picker, settings, and chat metadata.

import { icon, esc } from '../core/util.js'

// Ordered most-specific first so vendor-prefixed ids like "deepseek/deepseek-r1"
// or "anthropic/claude-sonnet-4.5" on OpenRouter/Ollama always match the real model brand.
const MODEL_RULES = [
  // DeepSeek
  [/deepseek/i, 'deepseek', 'DeepSeek'],
  // OpenAI / ChatGPT / Codex
  [/\bcodex\b|gpt-[0-9.]*-codex/i, 'codex', 'Codex'],
  [/\b(gpt|chatgpt|o1|o3|o4|whisper|dall-?e|sora)\b|^openai\//i, 'openai', 'OpenAI'],
  // Anthropic / Claude
  [/claude-?code/i, 'claudecode', 'Claude Code'],
  [/claude|^anthropic\//i, 'claude', 'Claude'],
  // Google / Antigravity / Gemini / Gemma
  [/antigravity|4[\s-]?neon|4[\s-]?carbon|4[\s-]?hydrogen|gemini-?helium|orchestrator/i, 'antigravity', 'Antigravity'],
  [/gemini-?cli/i, 'geminicli', 'Gemini CLI'],
  [/gemini/i, 'gemini', 'Gemini'],
  [/gemma/i, 'gemma', 'Gemma'],
  [/deepmind/i, 'deepmind', 'DeepMind'],
  [/vertex|^google\//i, 'google', 'Google'],
  // xAI / Grok
  [/grok/i, 'grok', 'Grok'],
  [/\bx-?ai\b|^xai\//i, 'xai', 'xAI'],
  // Meta / Llama
  [/llama|meta-?llama|^meta\//i, 'meta', 'Meta Llama'],
  // Qwen / Alibaba
  [/qwen|qwq|qvq|^alibaba\//i, 'qwen', 'Qwen'],
  // Mistral
  [/mistral|mixtral|codestral|devstral|pixtral|ministral|magistral|mathstral/i, 'mistral', 'Mistral'],
  // Moonshot / Kimi
  [/kimi/i, 'kimi', 'Kimi'],
  [/moonshot/i, 'moonshot', 'Moonshot'],
  // Zhipu / GLM / Z.ai
  [/chatglm/i, 'chatglm', 'ChatGLM'],
  [/\bglm[-0-9.]|zhipu/i, 'zhipu', 'Zhipu GLM'],
  [/\bz\.?ai\b|^z-ai\//i, 'zai', 'Z.ai'],
  // MiniMax
  [/minimax|abab/i, 'minimax', 'MiniMax'],
  // Cohere
  [/cohere|\bcommand[- ]?(r|a|light|nightly)/i, 'cohere', 'Cohere'],
  // Perplexity
  [/perplexity|\bsonar\b|r1-1776/i, 'perplexity', 'Perplexity'],
  // ByteDance / Doubao
  [/doubao|seed-?coder|bytedance/i, 'doubao', 'Doubao'],
  // 01.AI / Yi
  [/\byi[-0-9]|01-?ai/i, 'yi', 'Yi'],
  // Baidu / Ernie / Wenxin
  [/ernie|wenxin|baidu/i, 'wenxin', 'Ernie'],
  // Tencent / Hunyuan
  [/hunyuan|tencent/i, 'hunyuan', 'Hunyuan'],
  // StepFun
  [/stepfun|\bstep-[0-9]/i, 'stepfun', 'StepFun'],
  // InternLM
  [/internlm|internvl/i, 'internlm', 'InternLM'],
  // Baichuan
  [/baichuan/i, 'baichuan', 'Baichuan'],
  // iFlytek Spark
  [/sparkdesk|\bspark[-0-9]/i, 'spark', 'Spark'],
  // SenseTime
  [/sensenova|sensechat/i, 'sensechat', 'SenseNova'],
  // Microsoft / Phi / Copilot
  [/copilot/i, 'githubcopilot', 'GitHub Copilot'],
  [/\bphi[-0-9]|wizardlm|mai-ds|^microsoft\//i, 'microsoft', 'Microsoft'],
  // NVIDIA / Nemotron
  [/nemotron|nvidia/i, 'nvidia', 'NVIDIA'],
  // Amazon / Nova / Bedrock
  [/\bnova[- ]?(pro|lite|micro|premier|sonic|reel)|^amazon\//i, 'nova', 'Amazon Nova'],
  [/bedrock/i, 'bedrock', 'AWS Bedrock'],
  // IBM / Granite
  [/granite|\bibm\b/i, 'ibm', 'IBM Granite'],
  // AI21 / Jamba
  [/jamba|ai21/i, 'ai21', 'AI21'],
  // Nous Research / Hermes
  [/hermes|nous/i, 'nousresearch', 'Nous Research'],
  // Liquid AI
  [/\blfm[-0-9]|liquid/i, 'liquid', 'Liquid AI'],
  // Inflection / Pi
  [/inflection/i, 'inflection', 'Inflection'],
  // Aleph Alpha
  [/luminous|aleph/i, 'alephalpha', 'Aleph Alpha'],
  // Snowflake / Arctic
  [/snowflake|arctic/i, 'snowflake', 'Snowflake'],
  // Reka
  [/\breka\b/i, 'reka', 'Reka'],
  // Inception / Mercury
  [/mercury|inception/i, 'inception', 'Inception'],
  // Arcee
  [/arcee|virtuoso|trinity/i, 'arcee', 'Arcee'],
  // LongCat
  [/longcat/i, 'longcat', 'LongCat'],
  // Image / creative models
  [/\bflux\b/i, 'flux', 'Flux'],
  [/stable-?diffusion|sdxl|sd3|stability/i, 'stability', 'Stability AI'],
  [/midjourney/i, 'midjourney', 'Midjourney'],
  // Coding agent harnesses
  [/opencode/i, 'opencode', 'OpenCode'],
  [/cursor/i, 'cursor', 'Cursor'],
  [/windsurf/i, 'windsurf', 'Windsurf'],
  [/cline/i, 'cline', 'Cline'],
  [/kilo/i, 'kilo', 'Kilo'],
  [/roocode|\broo\b/i, 'roo', 'Roo'],
  [/\bv0\b/i, 'v0', 'v0'],
  [/replit/i, 'replit', 'Replit'],
]

const PROVIDER_RULES = [
  [/claude-?cli|claude\s*code/i, 'claudecode', 'Claude Code'],
  [/codex/i, 'codex', 'Codex'],
  [/opencode/i, 'opencode', 'OpenCode'],
  [/openrouter/i, 'openrouter', 'OpenRouter'],
  [/ollama|11434/i, 'ollama', 'Ollama'],
  [/lmstudio|lm[\s-]?studio|1234/i, 'lmstudio', 'LM Studio'],
  [/vllm/i, 'vllm', 'vLLM'],
  [/deepseek/i, 'deepseek', 'DeepSeek'],
  [/anthropic/i, 'anthropic', 'Anthropic'],
  [/gemini|generativelanguage/i, 'gemini', 'Google Gemini'],
  [/vertex/i, 'vertexai', 'Vertex AI'],
  [/groq/i, 'groq', 'Groq'],
  [/x\.ai|\bxai\b|grok/i, 'xai', 'xAI'],
  [/mistral/i, 'mistral', 'Mistral'],
  [/moonshot|kimi/i, 'kimi', 'Moonshot / Kimi'],
  [/zhipu|bigmodel|chatglm|api\.z\.ai|\bz\.ai\b/i, 'zhipu', 'Zhipu AI'],
  [/minimax/i, 'minimax', 'MiniMax'],
  [/dashscope|qwen|alibaba/i, 'qwen', 'Qwen'],
  [/cohere/i, 'cohere', 'Cohere'],
  [/perplexity/i, 'perplexity', 'Perplexity'],
  [/api\.llama\.com|\bmeta\s*llama\b/i, 'meta', 'Meta Llama'],
  [/inception/i, 'inception', 'Inception'],
  [/ai21/i, 'ai21', 'AI21'],
  [/huggingface|hf\.co/i, 'huggingface', 'HuggingFace'],
  [/fireworks/i, 'fireworks', 'Fireworks'],
  [/together/i, 'together', 'Together'],
  [/cerebras/i, 'cerebras', 'Cerebras'],
  [/deepinfra/i, 'deepinfra', 'DeepInfra'],
  [/sambanova/i, 'sambanova', 'SambaNova'],
  [/hyperbolic/i, 'hyperbolic', 'Hyperbolic'],
  [/lepton/i, 'leptonai', 'Lepton AI'],
  [/siliconflow|siliconcloud/i, 'siliconcloud', 'SiliconCloud'],
  [/novita/i, 'novita', 'Novita'],
  [/nebius/i, 'nebius', 'Nebius'],
  [/replicate/i, 'replicate', 'Replicate'],
  [/cloudflare|workers\.ai/i, 'cloudflare', 'Cloudflare'],
  [/azure/i, 'azureai', 'Azure AI'],
  [/bedrock|amazonaws/i, 'bedrock', 'AWS Bedrock'],
  [/nvidia|integrate\.api\.nvidia/i, 'nvidia', 'NVIDIA'],
  [/volcengine|ark\.cn|doubao/i, 'volcengine', 'Volcengine'],
  [/baseten/i, 'baseten', 'Baseten'],
  [/fal\.ai|\bfal\b/i, 'fal', 'fal'],
  [/featherless/i, 'featherless', 'Featherless'],
  [/friendli/i, 'friendli', 'Friendli'],
  [/kluster/i, 'kluster', 'Kluster'],
  [/modelscope/i, 'modelscope', 'ModelScope'],
  [/parasail/i, 'parasail', 'Parasail'],
  [/ppio/i, 'ppio', 'PPIO'],
  [/poe\.com|\bpoe\b/i, 'poe', 'Poe'],
  [/vercel/i, 'vercel', 'Vercel'],
  [/github|models\.inference\.ai/i, 'github', 'GitHub'],
  [/openai/i, 'openai', 'OpenAI'],
  [/antigravity|\bagy\b/i, 'antigravity', 'Antigravity'],
  [/acp/i, 'mcp', 'ACP'],
]

function matchRules(text, rules) {
  if (!text) return null
  for (const [re, key, alt] of rules) {
    if (re.test(text)) return { key, alt }
  }
  return null
}

/** Resolve logo `{ key, alt }` for a model, falling back to its provider. */
export function resolveModelLogo(modelId, modelLabel, provider) {
  const mText = `${modelId || ''} ${modelLabel || ''}`.trim()
  const hit = matchRules(mText, MODEL_RULES)
  if (hit) return hit
  if (provider) return resolveProviderLogo(provider)
  return null
}

/** Resolve logo `{ key, alt }` for a provider view/config. */
export function resolveProviderLogo(provider) {
  if (!provider) return null
  const text = [provider.id, provider.name, provider.baseUrl, provider.command, provider.kind]
    .filter(Boolean)
    .join(' ')
  const hit = matchRules(text, PROVIDER_RULES)
  if (hit) return hit
  if (provider.kind === 'claude-cli') return { key: 'claudecode', alt: 'Claude Code' }
  if (provider.kind === 'codex-cli') return { key: 'codex', alt: 'Codex' }
  if (provider.kind === 'opencode-cli') return { key: 'opencode', alt: 'OpenCode' }
  if (provider.kind === 'antigravity-cli') return { key: 'antigravity', alt: 'Antigravity' }
  if (provider.kind === 'anthropic') return { key: 'anthropic', alt: 'Anthropic' }
  if (provider.kind === 'gemini') return { key: 'gemini', alt: 'Gemini' }
  if (provider.kind === 'acp-stdio') return { key: 'mcp', alt: 'ACP' }
  return null
}

/** Render an `<img>` for a resolved model logo, falling back to a Tabler icon. */
export function modelLogoHtml(modelId, modelLabel, provider, cls = '') {
  const hit = resolveModelLogo(modelId, modelLabel, provider)
  if (!hit) return icon('sparkles', cls)
  return `<img class="brand-logo${cls ? ' ' + cls : ''}" src="/assets/models/${esc(hit.key)}.svg" alt="" title="${esc(hit.alt)}" loading="lazy" decoding="async" />`
}

/** Render an `<img>` for a provider tile, falling back to a Tabler icon. */
export function providerLogoHtml(provider, fallbackIcon = 'cpu', cls = '') {
  const hit = resolveProviderLogo(provider)
  if (!hit) return icon(fallbackIcon, cls)
  return `<img class="brand-logo${cls ? ' ' + cls : ''}" src="/assets/models/${esc(hit.key)}.svg" alt="" title="${esc(hit.alt)}" loading="lazy" decoding="async" />`
}
