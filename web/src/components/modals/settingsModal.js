// src/components/settingsModal.js — Rich, categorized Starsides settings dialog:
// Deep cross-tab search (`/`), breadcrumb header with per-section Restore defaults,
// General (Notifications, Sidebar, Confirmations), Appearance & Backgrounds,
// Chat, Diffs & Git, Terminal, Keybindings, Providers & Models, Defaults & safety,
// Projects, SSH & remote, Maintenance (Export/Import/Reset), and About.

import {
  state, on, setUI, setConfirmDeleteThread, setAvailableUpdate, providerById, saveJSON,
  EFFORTS, PERMISSION_MODES, effortLabel, permissionLabel, ALL_SIDEBAR_NAV_IDS,
} from '../../core/store.js'
import {
  saveSettings, openHub, openExplorer, fileManagerName, deleteProject,
} from '../../core/actions.js'
import { api } from '../../core/api.js'
import { icon, esc, el, openDropdown, openPopover, closePopover, armed, toast } from '../../core/util.js'
import {
  t, tp, bidi, fmtNumber, fmtBytes, fmtPercent,
  getResolvedLocale, getLocaleInfo, resolveAuto, setLocale, SUPPORTED_LOCALES,
} from '../../core/i18n.js'
import { openModal } from './modal.js'
import { openOwnerPortal } from './ownerModal.js'
import { openAddProject, openEditProject } from './addProject.js'
import { HUB_ITEMS, HUB_ICONS } from '../hubView.js'
import { projectTileHtml, isImageProjectIcon } from '../../lib/projectIcon.js'
import {
  openAuthFlowModal, renderAccountCardHtml, billingMeta,
  emailBlurHtml, maskEmailsHtml, redactEmailsPlain, cleanAccountText, handleEmailBlurClick,
} from './authFlowModal.js'
import { modelLogoHtml, providerLogoHtml } from '../../lib/modelLogos.js'
import { CATALOG_CATEGORIES, OFFICIAL_PROVIDERS } from '../../lib/providerCatalog.js'
import {
  BACKGROUND_PRESETS, BACKGROUND_PLACEMENTS, SIDEBAR_GLASS_MODES, SIDEBAR_GLASS_TONES,
  customBgUrl, applyAppearance, getSidebarGlass, setSidebarGlass,
} from '../../lib/backgrounds.js'

export const PROVIDER_KINDS = [
  {
    value: 'openai-compatible',
    labelKey: 'settings.providers.kinds.openaiCompatible.label',
    subKey: 'settings.providers.kinds.openaiCompatible.sub',
    get label() { return t(this.labelKey) },
    get sub() { return t(this.subKey) },
    http: true,
    url: 'https://api.openai.com/v1',
  },
  {
    value: 'anthropic',
    label: 'Anthropic',
    subKey: 'settings.providers.kinds.anthropic.sub',
    get sub() { return t(this.subKey) },
    http: true,
    url: 'https://api.anthropic.com',
  },
  { value: 'gemini', label: 'Gemini', sub: 'Google Generative Language API', http: true, url: 'https://generativelanguage.googleapis.com/v1beta' },
  { value: 'claude-cli', label: 'Claude CLI', sub: 'claude -p --output-format stream-json', cli: 'claude' },
  { value: 'codex-cli', label: 'Codex CLI', sub: 'codex exec --json', cli: 'codex' },
  { value: 'opencode-cli', label: 'OpenCode CLI', sub: 'opencode run --format json', cli: 'opencode' },
  { value: 'antigravity-cli', label: 'Antigravity CLI', sub: 'agy --output-format stream-json (Gemini 4 Neon, Carbon, Hydrogen)', cli: 'agy' },
  {
    value: 'acp-stdio',
    label: 'ACP Stdio',
    subKey: 'settings.providers.kinds.acpStdio.sub',
    get sub() { return t(this.subKey) },
    cli: 'npx @zed-industries/claude-code-acp',
  },
]
const kindInfo = (k) => PROVIDER_KINDS.find((x) => x.value === k) || PROVIDER_KINDS[0]
const isHttp = (k) => !!kindInfo(k).http

const TABS = [
  { id: 'general', labelKey: 'settings.tabs.general', get label() { return t(this.labelKey) }, icon: 'settings', badge: 'slate', groupKey: '', get group() { return '' } },
  { id: 'appearance', labelKey: 'settings.tabs.appearance', get label() { return t(this.labelKey) }, icon: 'palette', badge: 'indigo', groupKey: '', get group() { return '' } },
  { id: 'chat', labelKey: 'settings.tabs.chat', get label() { return t(this.labelKey) }, icon: 'message', badge: 'blue', groupKey: '', get group() { return '' } },
  { id: 'diffs', labelKey: 'settings.tabs.diffs', get label() { return t(this.labelKey) }, icon: 'file-diff', badge: 'teal', groupKey: '', get group() { return '' } },
  { id: 'terminal', labelKey: 'settings.tabs.terminal', get label() { return t(this.labelKey) }, icon: 'terminal-2', badge: 'graphite', groupKey: '', get group() { return '' } },
  { id: 'shortcuts', labelKey: 'settings.tabs.shortcuts', get label() { return t(this.labelKey) }, icon: 'command', badge: 'green', groupKey: '', get group() { return '' } },
  { id: 'providers', labelKey: 'settings.tabs.providers', get label() { return t(this.labelKey) }, icon: 'cpu', badge: 'violet', groupKey: 'settings.nav.groups.agents', get group() { return t(this.groupKey) } },
  { id: 'agents', labelKey: 'settings.tabs.agents', get label() { return t(this.labelKey) }, icon: 'shield-lock', badge: 'amber', groupKey: 'settings.nav.groups.agents', get group() { return t(this.groupKey) } },
  { id: 'projects', labelKey: 'settings.tabs.projects', get label() { return t(this.labelKey) }, icon: 'folder', badge: 'orange', groupKey: 'settings.nav.groups.code', get group() { return t(this.groupKey) } },
  { id: 'connections', labelKey: 'settings.tabs.connections', get label() { return t(this.labelKey) }, icon: 'server', badge: 'cyan', groupKey: 'settings.nav.groups.code', get group() { return t(this.groupKey) } },
  { id: 'maintenance', labelKey: 'settings.tabs.maintenance', get label() { return t(this.labelKey) }, icon: 'adjustments', badge: 'rose', groupKey: 'settings.nav.groups.app', get group() { return t(this.groupKey) } },
  { id: 'about', labelKey: 'settings.tabs.about', get label() { return t(this.labelKey) }, icon: 'info-circle', badge: 'sky', groupKey: 'settings.nav.groups.app', get group() { return t(this.groupKey) } },
]

const PROJECT_ORDER_OPTIONS = [
  { value: 'recent', labelKey: 'settings.general.projectOrder.options.recent.label', subKey: 'settings.general.projectOrder.options.recent.sub', get label() { return t(this.labelKey) }, get sub() { return t(this.subKey) } },
  { value: 'name', labelKey: 'settings.general.projectOrder.options.name.label', subKey: 'settings.general.projectOrder.options.name.sub', get label() { return t(this.labelKey) }, get sub() { return t(this.subKey) } },
  { value: 'created', labelKey: 'settings.general.projectOrder.options.created.label', subKey: 'settings.general.projectOrder.options.created.sub', get label() { return t(this.labelKey) }, get sub() { return t(this.subKey) } },
]

const SCROLLBACK_OPTIONS = [
  { value: '1000', lines: 1000, get label() { return tp('settings.terminal.scrollback.lines', this.lines) } },
  { value: '5000', lines: 5000, get label() { return tp('settings.terminal.scrollback.lines', this.lines) } },
  { value: '10000', lines: 10000, get label() { return tp('settings.terminal.scrollback.lines', this.lines) } },
  { value: '25000', lines: 25000, get label() { return tp('settings.terminal.scrollback.lines', this.lines) } },
]

const SSH_TIMEOUT_OPTIONS = [
  { value: '15', get label() { return tp('time.seconds', 15) } },
  { value: '30', get label() { return tp('time.seconds', 30) } },
  { value: '60', get label() { return tp('time.seconds', 60) } },
  { value: '120', get label() { return tp('time.minutes', 2) } },
  { value: '300', get label() { return tp('time.minutes', 5) } },
]

function foldSearch(str) {
  return String(str || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLocaleLowerCase(getResolvedLocale())
}

function localeCurrentLabel(pref) {
  if (pref === 'auto') {
    return t('settings.general.language.auto', { detected: getLocaleInfo(resolveAuto()).nativeName })
  }
  return getLocaleInfo(pref || 'en').nativeName
}

function localeOptions() {
  const detected = getLocaleInfo(resolveAuto()).nativeName
  const sysTag = typeof navigator !== 'undefined' ? (navigator.language || '') : ''
  return [
    {
      value: 'auto',
      label: t('settings.general.language.auto', { detected }),
      sub: sysTag || undefined,
    },
    ...SUPPORTED_LOCALES.map((loc) => ({
      value: loc.code,
      label: loc.nativeName,
      sub: loc.englishName,
    })),
  ]
}

function shellDisplayLabel(sh) {
  if (!sh) return ''
  if (sh.id === 'cmd') return t('settings.terminal.shells.cmd')
  return sh.label || sh.id
}

const TAB_DEFAULTS = {
  general: () => ({
    inAppNotifications: true,
    desktopNotifications: false,
    sidebarNavItems: [...ALL_SIDEBAR_NAV_IDS],
    projectOrder: 'recent',
    workingSection: true,
    showSettledSection: true,
    showHostTelemetry: true,
    confirmDeleteThread: true,
    confirmSettleThread: false,
    confirmDeleteProject: true,
    confirmCloseTerminal: false,
  }),
  appearance: () => ({
    chatFontSize: 15,
    compactDensity: false,
    reducedMotion: false,
    blurEmails: true,
    backgroundPreset: 'none',
    backgroundPlacement: 'sidebar-header',
    backgroundOpacity: 85,
  }),
  chat: () => ({
    sendKey: 'enter',
    showContextRing: true,
    expandWorkByDefault: false,
    showMessageMeta: true,
    showTimestamps: true,
  }),
  diffs: () => ({
    autoCheckpoints: true,
    defaultWorktree: false,
    autoOpenDiffOnFinish: false,
    diffWrapLines: false,
  }),
  terminal: () => ({
    terminalDefaultShell: '',
    terminalFontSize: 13,
    terminalCursorStyle: 'bar',
    terminalCursorBlink: true,
    terminalScrollback: 5000,
  }),
  agents: () => ({
    defaultEffort: 'High',
    defaultPermissionMode: 'supervised',
    customInstructions: '',
  }),
  connections: () => ({
    enableSshTools: true,
    sshDefaultTimeoutSecs: 60,
  }),
}

/** Deep searchable index so typing in Settings search finds any preference across all tabs. */
const SETTINGS_INDEX = [
  // General
  { tab: 'general', key: 'locale', sectionKey: 'settings.general.language.heading', titleKey: 'settings.general.language.title', subKey: 'settings.general.language.sub', rawKeywords: 'language locale translation idioma sprache langue 言語 语言 لغة' },
  { tab: 'general', key: 'desktopNotifications', sectionKey: 'settings.general.notifications.heading', titleKey: 'settings.general.desktopNotifications.title', subKey: 'settings.index.desktopNotifications.sub', keywordsKey: 'settings.index.desktopNotifications.keywords', rawKeywords: 'notifications desktop alerts os banner system notify' },
  { tab: 'general', key: 'inAppNotifications', sectionKey: 'settings.general.notifications.heading', titleKey: 'settings.general.inAppNotifications.title', subKey: 'settings.index.inAppNotifications.sub', keywordsKey: 'settings.index.inAppNotifications.keywords', rawKeywords: 'notifications in-app toast alert notify background thread' },
  { tab: 'general', key: 'sidebarNavItems', sectionKey: 'settings.general.sidebar.heading', titleKey: 'settings.general.sidebarNav.title', subKey: 'settings.index.sidebarNavItems.sub', keywordsKey: 'settings.index.sidebarNavItems.keywords', rawKeywords: 'sidebar navigation entries prs scheduled ideas skills connectors ssh nav links menu' },
  { tab: 'general', key: 'projectOrder', sectionKey: 'settings.general.sidebar.heading', titleKey: 'settings.general.projectOrder.title', subKey: 'settings.general.projectOrder.sub', keywordsKey: 'settings.index.projectOrder.keywords', rawKeywords: 'sidebar project order sort alphabetical recent created' },
  { tab: 'general', key: 'workingSection', sectionKey: 'settings.general.sidebar.heading', titleKey: 'settings.general.workingSection.title', subKey: 'settings.index.workingSection.sub', keywordsKey: 'settings.index.workingSection.keywords', rawKeywords: 'sidebar working section active running inbox fold' },
  { tab: 'general', key: 'showSettledSection', sectionKey: 'settings.general.sidebar.heading', titleKey: 'settings.general.settledSection.title', subKey: 'settings.index.showSettledSection.sub', keywordsKey: 'settings.index.showSettledSection.keywords', rawKeywords: 'sidebar settled section archive footer' },
  { tab: 'general', key: 'showHostTelemetry', sectionKey: 'settings.general.sidebar.heading', titleKey: 'settings.general.hostTelemetry.title', subKey: 'settings.index.showHostTelemetry.sub', keywordsKey: 'settings.index.showHostTelemetry.keywords', rawKeywords: 'host telemetry cpu ram memory disk info card' },
  { tab: 'general', key: 'confirmSettleThread', sectionKey: 'settings.general.confirmations.heading', titleKey: 'settings.index.confirmSettleThread.title', subKey: 'settings.index.confirmSettleThread.sub', keywordsKey: 'settings.index.confirmSettleThread.keywords', rawKeywords: 'confirmations archive settle second click' },
  { tab: 'general', key: 'confirmDeleteThread', sectionKey: 'settings.general.confirmations.heading', titleKey: 'settings.index.confirmDeleteThread.title', subKey: 'settings.index.confirmDeleteThread.sub', keywordsKey: 'settings.index.confirmDeleteThread.keywords', rawKeywords: 'confirmations delete thread remove prompt modal' },
  { tab: 'general', key: 'confirmDeleteProject', sectionKey: 'settings.general.confirmations.heading', titleKey: 'settings.general.confirmDeleteProject.title', subKey: 'settings.index.confirmDeleteProject.sub', keywordsKey: 'settings.index.confirmDeleteProject.keywords', rawKeywords: 'confirmations remove delete project confirm' },
  { tab: 'general', key: 'confirmCloseTerminal', sectionKey: 'settings.general.confirmations.heading', titleKey: 'settings.general.confirmCloseTerminal.title', subKey: 'settings.index.confirmCloseTerminal.sub', keywordsKey: 'settings.index.confirmCloseTerminal.keywords', rawKeywords: 'confirmations terminal shell close tab confirm' },
  // Appearance
  { tab: 'appearance', key: 'chatFontSize', sectionKey: 'settings.appearance.typography.heading', titleKey: 'settings.appearance.chatFontSize.title', subKey: 'settings.index.chatFontSize.sub', keywordsKey: 'settings.index.chatFontSize.keywords', rawKeywords: 'appearance typography chat font size zoom scale text' },
  { tab: 'appearance', key: 'compactDensity', sectionKey: 'settings.appearance.typography.heading', titleKey: 'settings.appearance.density.title', subKey: 'settings.index.compactDensity.sub', keywordsKey: 'settings.index.compactDensity.keywords', rawKeywords: 'appearance interface density compact dense spacing rows' },
  { tab: 'appearance', key: 'reducedMotion', sectionKey: 'settings.appearance.typography.heading', titleKey: 'settings.appearance.reducedMotion.title', subKey: 'settings.index.reducedMotion.sub', keywordsKey: 'settings.index.reducedMotion.keywords', rawKeywords: 'appearance reduced motion animation accessibility' },
  { tab: 'appearance', key: 'blurEmails', sectionKey: 'settings.appearance.privacy.heading', titleKey: 'settings.index.blurEmails.title', subKey: 'settings.index.blurEmails.sub', keywordsKey: 'settings.index.blurEmails.keywords', rawKeywords: 'privacy blur email hide mask stream' },
  { tab: 'appearance', key: 'sidebarGlass', sectionKey: 'settings.appearance.glass.heading', titleKey: 'settings.index.sidebarGlass.title', subKey: 'settings.index.sidebarGlass.sub', keywordsKey: 'settings.index.sidebarGlass.keywords', rawKeywords: 'acrylic mica glass blur tint wallpaper window frame sidebar' },
  { tab: 'appearance', key: 'backgroundPreset', sectionKey: 'settings.appearance.background.heading', titleKey: 'settings.index.backgroundPreset.title', subKey: 'settings.index.backgroundPreset.sub', keywordsKey: 'settings.index.backgroundPreset.keywords', rawKeywords: 'background wallpaper theme nebula image upload custom' },
  // Chat
  { tab: 'chat', key: 'sendKey', sectionKey: 'settings.chat.composer.heading', titleKey: 'settings.index.sendKey.title', subKey: 'settings.index.sendKey.sub', keywordsKey: 'settings.index.sendKey.keywords', rawKeywords: 'chat composer send shortcut enter ctrl shift submit newline' },
  { tab: 'chat', key: 'showContextRing', sectionKey: 'settings.chat.composer.heading', titleKey: 'settings.chat.contextRing.title', subKey: 'settings.index.showContextRing.sub', keywordsKey: 'settings.index.showContextRing.keywords', rawKeywords: 'chat context window meter tokens budget ring usage' },
  { tab: 'chat', key: 'expandWorkByDefault', sectionKey: 'settings.chat.messages.heading', titleKey: 'settings.chat.expandWork.title', subKey: 'settings.index.expandWorkByDefault.sub', keywordsKey: 'settings.index.expandWorkByDefault.keywords', rawKeywords: 'chat thinking timeline tools work log expand collapse' },
  { tab: 'chat', key: 'showMessageMeta', sectionKey: 'settings.chat.messages.heading', titleKey: 'settings.chat.messageMeta.title', subKey: 'settings.index.showMessageMeta.sub', keywordsKey: 'settings.index.showMessageMeta.keywords', rawKeywords: 'chat response metadata tokens cost speed model footer' },
  { tab: 'chat', key: 'showTimestamps', sectionKey: 'settings.chat.messages.heading', titleKey: 'settings.chat.timestamps.title', subKey: 'settings.index.showTimestamps.sub', keywordsKey: 'settings.index.showTimestamps.keywords', rawKeywords: 'chat timestamps time clock date relative' },
  // Diffs & Git
  { tab: 'diffs', key: 'autoCheckpoints', sectionKey: 'settings.diffs.checkpoints.heading', titleKey: 'settings.diffs.autoCheckpoints.title', subKey: 'settings.index.autoCheckpoints.sub', keywordsKey: 'settings.index.autoCheckpoints.keywords', rawKeywords: 'diffs git checkpoints rollback snapshot restore' },
  { tab: 'diffs', key: 'defaultWorktree', sectionKey: 'settings.diffs.checkpoints.heading', titleKey: 'settings.diffs.defaultWorktree.title', subKey: 'settings.index.defaultWorktree.sub', keywordsKey: 'settings.index.defaultWorktree.keywords', rawKeywords: 'diffs git branch worktree isolated' },
  { tab: 'diffs', key: 'autoOpenDiffOnFinish', sectionKey: 'settings.diffs.viewer.heading', titleKey: 'settings.diffs.autoOpenDiff.title', subKey: 'settings.index.autoOpenDiffOnFinish.sub', keywordsKey: 'settings.index.autoOpenDiffOnFinish.keywords', rawKeywords: 'diff drawer auto open changes' },
  { tab: 'diffs', key: 'diffWrapLines', sectionKey: 'settings.diffs.viewer.heading', titleKey: 'settings.diffs.wrapLines.title', subKey: 'settings.index.diffWrapLines.sub', keywordsKey: 'settings.index.diffWrapLines.keywords', rawKeywords: 'word wrap horizontal scroll diff' },
  // Terminal
  { tab: 'terminal', key: 'terminalDefaultShell', sectionKey: 'settings.terminal.shell.heading', titleKey: 'settings.terminal.defaultShell.title', subKey: 'settings.index.terminalDefaultShell.sub', keywordsKey: 'settings.index.terminalDefaultShell.keywords', rawKeywords: 'terminal default shell powershell cmd pwsh bash wsl' },
  { tab: 'terminal', key: 'terminalFontSize', sectionKey: 'settings.terminal.shell.heading', titleKey: 'settings.terminal.fontSize.aria', subKey: 'settings.index.terminalFontSize.sub', keywordsKey: 'settings.index.terminalFontSize.keywords', rawKeywords: 'terminal xterm font size mono' },
  { tab: 'terminal', key: 'terminalCursorStyle', sectionKey: 'settings.terminal.shell.heading', titleKey: 'settings.terminal.cursorStyle.title', subKey: 'settings.index.terminalCursorStyle.sub', keywordsKey: 'settings.index.terminalCursorStyle.keywords', rawKeywords: 'terminal cursor bar block underline' },
  { tab: 'terminal', key: 'terminalCursorBlink', sectionKey: 'settings.terminal.shell.heading', titleKey: 'settings.terminal.cursorBlink.title', subKey: 'settings.index.terminalCursorBlink.sub', keywordsKey: 'settings.index.terminalCursorBlink.keywords', rawKeywords: 'terminal blink cursor' },
  { tab: 'terminal', key: 'terminalScrollback', sectionKey: 'settings.terminal.shell.heading', titleKey: 'settings.terminal.scrollback.title', subKey: 'settings.index.terminalScrollback.sub', keywordsKey: 'settings.index.terminalScrollback.keywords', rawKeywords: 'terminal history lines buffer scrollback' },
  // Keybindings
  { tab: 'shortcuts', key: 'keybindings', sectionKey: 'settings.shortcuts.keyboardSection', titleKey: 'settings.general.links.shortcuts', subKey: 'settings.index.keybindings.sub', keywordsKey: 'settings.index.keybindings.keywords', rawKeywords: 'keybindings hotkeys ctrl k keys shortcuts' },
  // Providers
  { tab: 'providers', key: 'providersList', sectionKey: 'settings.tabs.providers', titleKey: 'settings.index.providersList.title', subKey: 'settings.index.providersList.sub', keywordsKey: 'settings.index.providersList.keywords', rawKeywords: 'providers models claude openai gemini codex antigravity openrouter ollama api key oauth login' },
  // Defaults & safety
  { tab: 'agents', key: 'defaultProviderId', sectionKey: 'settings.agents.newThread.heading', titleKey: 'settings.index.defaultProviderId.title', subKey: 'settings.index.defaultProviderId.sub', keywordsKey: 'settings.index.defaultProviderId.keywords', rawKeywords: 'default model provider effort' },
  { tab: 'agents', key: 'defaultPermissionMode', sectionKey: 'settings.agents.permissions.heading', titleKey: 'settings.agents.permissionMode.title', subKey: 'settings.index.defaultPermissionMode.sub', keywordsKey: 'settings.index.defaultPermissionMode.keywords', rawKeywords: 'permissions supervised auto-accept full access safety approval' },
  { tab: 'agents', key: 'customInstructions', sectionKey: 'settings.agents.instructions.heading', titleKey: 'settings.index.customInstructions.title', subKey: 'settings.index.customInstructions.sub', keywordsKey: 'settings.index.customInstructions.keywords', rawKeywords: 'custom instructions system prompt rules persona' },
  // Projects
  { tab: 'projects', key: 'projectsList', sectionKey: 'settings.tabs.projects', titleKey: 'settings.index.projectsList.title', subKey: 'settings.index.projectsList.sub', keywordsKey: 'settings.index.projectsList.keywords', rawKeywords: 'projects folders repositories workspace add edit remove' },
  // SSH & remote
  { tab: 'connections', key: 'enableSshTools', sectionKey: 'settings.connections.agentAccess.heading', titleKey: 'settings.connections.enableSsh.title', subKey: 'settings.index.enableSshTools.sub', keywordsKey: 'settings.index.enableSshTools.keywords', rawKeywords: 'ssh vps mcp remote servers' },
  { tab: 'connections', key: 'sshDefaultTimeoutSecs', sectionKey: 'settings.connections.agentAccess.heading', titleKey: 'settings.connections.sshTimeout.title', subKey: 'settings.index.sshDefaultTimeoutSecs.sub', keywordsKey: 'settings.index.sshDefaultTimeoutSecs.keywords', rawKeywords: 'ssh timeout seconds command' },
  // Maintenance
  { tab: 'maintenance', key: 'updateChannel', sectionKey: 'settings.maintenance.updates.heading', titleKey: 'settings.index.updateChannel.title', subKey: 'settings.index.updateChannel.sub', keywordsKey: 'settings.index.updateChannel.keywords', rawKeywords: 'update github release nightly main stable version download install' },
  { tab: 'maintenance', key: 'autoCheckUpdates', sectionKey: 'settings.maintenance.updates.heading', titleKey: 'settings.maintenance.autoCheck.title', subKey: 'settings.index.autoCheckUpdates.sub', keywordsKey: 'settings.index.autoCheckUpdates.keywords', rawKeywords: 'auto update check launch startup' },
  { tab: 'maintenance', key: 'telemetryEnabled', sectionKey: 'settings.maintenance.telemetry.heading', titleKey: 'settings.maintenance.telemetry.title', subKey: 'settings.index.telemetryEnabled.sub', keywordsKey: 'settings.index.telemetryEnabled.keywords', rawKeywords: 'telemetry privacy analytics anonymous opt-out do not track payload' },
  { tab: 'maintenance', key: 'exportSettings', sectionKey: 'settings.maintenance.backup.heading', titleKey: 'settings.index.exportSettings.title', subKey: 'settings.index.exportSettings.sub', keywordsKey: 'settings.index.exportSettings.keywords', rawKeywords: 'backup json export import' },
  { tab: 'maintenance', key: 'resetAll', sectionKey: 'settings.maintenance.state.heading', titleKey: 'settings.index.resetAll.title', subKey: 'settings.index.resetAll.sub', keywordsKey: 'settings.index.resetAll.keywords', rawKeywords: 'reset restore clear cache defaults' },
  // About
  { tab: 'about', key: 'aboutInfo', sectionKey: 'settings.tabs.about', titleKey: 'settings.about.title', subKey: 'settings.index.aboutInfo.sub', keywordsKey: 'settings.index.aboutInfo.keywords', rawKeywords: 'about version host os daemon' },
]

export function providerStatus(p) {
  if (!p.enabled) return { label: t('settings.providers.status.disabled'), cls: '' }
  if (p.authState === 'pending') return { label: t('settings.providers.status.signingIn'), cls: 'info' }
  if (p.authState === 'expired') return { label: t('settings.providers.status.expired'), cls: 'danger' }
  if (p.authSupported && p.authState === 'signed-out') return { label: t('settings.providers.status.signInRequired'), cls: 'warn' }
  if (p.available) return { label: t('settings.providers.status.connected'), cls: 'ok' }
  if (!isHttp(p.kind)) return { label: t('settings.providers.status.cliNotFound'), cls: 'warn' }
  if (!p.hasApiKey && !/localhost|127\.0\.0\.1|0\.0\.0\.0/.test(p.baseUrl || '')) return { label: t('settings.providers.status.notConnected'), cls: 'warn' }
  return { label: t('settings.providers.status.unavailable'), cls: 'danger' }
}

function authMeta(kind) {
  if (kind === 'antigravity-cli') {
    return {
      btn: t('settings.providers.auth.signInWith', { provider: 'Google' }),
      shortBtn: t('settings.providers.auth.signInWith', { provider: 'Google' }),
      logo: '/assets/models/google.svg',
      invertOnLight: false,
      signedOutTitle: t('settings.providers.auth.accountNotConnected', { provider: 'Google' }),
      signedOutSub: t('settings.providers.auth.google.signedOutSub'),
      pendingTitle: t('settings.providers.auth.waitingFor', { provider: 'Google' }),
      pendingSub: t('settings.providers.auth.pendingSub'),
      signedInTitle: t('settings.providers.auth.connectedTo', { provider: 'Google' }),
    }
  }
  if (kind === 'claude-cli') {
    return {
      btn: t('settings.providers.auth.signInWith', { provider: 'Anthropic' }),
      shortBtn: t('settings.providers.auth.signIn'),
      logo: '/assets/models/claude.svg',
      invertOnLight: false,
      signedOutTitle: t('settings.providers.auth.accountNotConnected', { provider: 'Anthropic' }),
      signedOutSub: t('settings.providers.auth.claude.signedOutSub'),
      pendingTitle: t('settings.providers.auth.waitingFor', { provider: 'Anthropic' }),
      pendingSub: t('settings.providers.auth.pendingSub'),
      signedInTitle: t('settings.providers.auth.connectedTo', { provider: 'Anthropic' }),
    }
  }
  if (kind === 'codex-cli') {
    return {
      btn: t('settings.providers.auth.signInWith', { provider: 'OpenAI' }),
      shortBtn: t('settings.providers.auth.signIn'),
      logo: '/assets/models/openai.svg',
      invertOnLight: true,
      signedOutTitle: t('settings.providers.auth.accountNotConnected', { provider: 'OpenAI' }),
      signedOutSub: t('settings.providers.auth.codex.signedOutSub'),
      pendingTitle: t('settings.providers.auth.waitingFor', { provider: 'OpenAI' }),
      pendingSub: t('settings.providers.auth.pendingSub'),
      signedInTitle: t('settings.providers.auth.connectedTo', { provider: 'OpenAI' }),
    }
  }
  return null
}

function tabLabel(id) {
  return TABS.find((tab) => tab.id === id)?.label || t('settings.title')
}

export function mountSettings() {
  let modal = null
  let shell = null
  let body = null
  let crumbCur = null
  let restoreBtn = null
  let searchInput = null
  let nav = { stack: [], index: -1 }
  let navFilter = ''
  let editor = null
  let availableShells = [
    { id: 'powershell', label: 'PowerShell' },
    { id: 'cmd', get label() { return t('terminal.shell.cmd') } },
  ]
  let customInstructionsDraft = null
  let customInstructionsDirty = false
  let pendingHighlightKey = null
  let updateInfo = state.availableUpdate
  let updateBusy = false
  let updateInstalling = false
  let updateError = ''
  let telemetryPreview = null
  let telemetryPreviewOpen = false
  let telemetryEndpointDraft = null
  let aboutVerClicks = 0
  let aboutVerTimer = null
  const authBusy = new Set()
  const prevAuthState = new Map()
  const expandedAccounts = new Set()

  function loadShells() {
    api.terminalShells().then((list) => {
      if (Array.isArray(list) && list.length) {
        availableShells = list
        if (modal && state.ui.settingsTab === 'terminal') renderBody()
      }
    }).catch(() => {})
  }

  function open(tab) {
    if (modal) { go(tab); return }
    navFilter = ''
    customInstructionsDraft = null
    customInstructionsDirty = false
    loadShells()

    shell = el(`<div class="settings">
      <aside class="set-nav">
        <div class="set-nav-head" data-set-nav-head>${esc(t('settings.title'))}</div>
        <label class="set-search">
          ${icon('search')}
          <input type="search" placeholder="${esc(t('common.search'))}" aria-label="${esc(t('settings.nav.searchAria'))}" autocomplete="off" spellcheck="false" />
          <kbd class="set-search-kbd" aria-hidden="true">/</kbd>
        </label>
        <div class="set-nav-scroll" data-nav></div>
      </aside>
      <section class="set-pane">
        <div class="set-top">
          <div class="capsule" role="group" data-hist-group aria-label="${esc(t('settings.nav.historyAria'))}">
            <button type="button" data-hist="-1" aria-label="${esc(t('common.back'))}">${icon('chevron-left')}</button>
            <span class="sep"></span>
            <button type="button" data-hist="1" aria-label="${esc(t('common.forward'))}">${icon('chevron-right')}</button>
          </div>
          <div class="set-top-title" data-crumb-cur></div>
          <div class="set-top-right">
            <button type="button" class="btn sm btn-ghost set-restore-btn hidden" data-restore-tab title="${esc(t('settings.restore.tooltip'))}">${icon('refresh', 'ti-xs')}<span>${esc(t('common.reset'))}</span></button>
            <button type="button" class="close-orb" data-close aria-label="${esc(t('settings.nav.closeAria'))}">${icon('x')}</button>
          </div>
        </div>
        <div class="set-body"></div>
      </section>
    </div>`)

    body = shell.querySelector('.set-body')
    crumbCur = shell.querySelector('[data-crumb-cur]')
    restoreBtn = shell.querySelector('[data-restore-tab]')
    searchInput = shell.querySelector('.set-search input')
    nav = { stack: [], index: -1 }

    shell.querySelector('[data-close]').addEventListener('click', () => setUI({ settings: false }))
    shell.querySelectorAll('[data-hist]').forEach((b) => b.addEventListener('click', () => step(Number(b.dataset.hist))))
    restoreBtn.addEventListener('click', () => restoreCurrentTabDefaults())

    searchInput.addEventListener('input', () => {
      navFilter = searchInput.value.trim()
      renderAll()
    })
    searchInput.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && searchInput.value) {
        e.preventDefault()
        e.stopPropagation()
        searchInput.value = ''
        navFilter = ''
        renderAll()
      } else if (e.key === 'Enter' && navFilter) {
        const firstHit = body.querySelector('[data-search-jump]')
        if (firstHit) { e.preventDefault(); firstHit.click() }
      }
    })

    shell.addEventListener('keydown', (e) => {
      if (e.key === '/' && !e.ctrlKey && !e.metaKey && !e.altKey) {
        const tag = document.activeElement?.tagName
        if (tag !== 'INPUT' && tag !== 'TEXTAREA' && !document.activeElement?.isContentEditable) {
          e.preventDefault()
          searchInput.focus()
          searchInput.select()
        }
      }
    })

    shell.querySelector('[data-nav]').addEventListener('click', (e) => {
      const b = e.target.closest('[data-tab]')
      if (b) {
        if (navFilter) {
          navFilter = ''
          searchInput.value = ''
        }
        go(b.dataset.tab)
      }
    })

    body.addEventListener('click', onBodyClick)
    body.addEventListener('input', onBodyInput)
    body.addEventListener('change', onBodyChange)
    body.addEventListener('dragover', onBodyDragOver)
    body.addEventListener('dragleave', onBodyDragLeave)
    body.addEventListener('drop', onBodyDrop)
    body.addEventListener('submit', (e) => e.preventDefault())

    modal = openModal(shell, {
      label: t('settings.title'),
      onClose: () => {
        modal = null
        editor = null
        navFilter = ''
        customInstructionsDraft = null
        customInstructionsDirty = false
        if (state.ui.settings) setUI({ settings: false })
      },
    })
    go(tab, false)
  }

  function syncShellChrome() {
    if (!shell) return
    const head = shell.querySelector('[data-set-nav-head]')
    if (head) head.textContent = t('settings.title')
    if (searchInput) {
      searchInput.placeholder = t('common.search')
      searchInput.setAttribute('aria-label', t('settings.nav.searchAria'))
    }
    shell.querySelector('[data-hist-group]')?.setAttribute('aria-label', t('settings.nav.historyAria'))
    const [b, f] = shell.querySelectorAll('[data-hist]')
    if (b) b.setAttribute('aria-label', t('common.back'))
    if (f) f.setAttribute('aria-label', t('common.forward'))
    if (restoreBtn) {
      restoreBtn.title = t('settings.restore.tooltip')
      const sp = restoreBtn.querySelector('span')
      if (sp && !restoreBtn.dataset.armed) sp.textContent = t('common.reset')
    }
    shell.querySelector('[data-close]')?.setAttribute('aria-label', t('settings.nav.closeAria'))
    modal?.setLabel(t('settings.title'))
  }

  function close() {
    if (modal) modal.close()
  }

  function go(tab, animateBack = false) {
    const nextTab = TABS.some((x) => x.id === tab) ? tab : 'general'
    if (nav.stack[nav.index] !== nextTab) {
      nav.stack = nav.stack.slice(0, nav.index + 1)
      nav.stack.push(nextTab)
      nav.index = nav.stack.length - 1
    }
    state.ui.settingsTab = nextTab
    renderAll(animateBack)
  }

  function step(dir) {
    const next = nav.index + dir
    if (next < 0 || next >= nav.stack.length) return
    nav.index = next
    state.ui.settingsTab = nav.stack[next]
    renderAll(dir < 0)
  }

  function matchingEntries(q) {
    const folded = foldSearch(q)
    if (!folded) return []
    const tokens = folded.split(/\s+/).filter(Boolean)
    return SETTINGS_INDEX.filter((item) => {
      const tab = TABS.find((tb) => tb.id === item.tab)
      const hay = foldSearch([
        t(item.titleKey),
        t(item.subKey),
        t(item.sectionKey),
        item.keywordsKey ? t(item.keywordsKey) : '',
        item.rawKeywords || '',
        tab?.label || '',
        tab?.id || '',
      ].join(' '))
      return tokens.every((tok) => hay.includes(tok))
    })
  }

  function renderAll(back = false) {
    renderNav()
    renderBody(back)
  }

  function renderNav() {
    if (!shell) return
    const box = shell.querySelector('[data-nav]')
    const foldedFilter = foldSearch(navFilter)
    const hits = navFilter ? matchingEntries(navFilter) : []
    const hitCounts = new Map()
    for (const h of hits) hitCounts.set(h.tab, (hitCounts.get(h.tab) || 0) + 1)

    let html = ''
    let group = null
    let rendered = 0
    for (const tab of TABS) {
      const labelMatch = !foldedFilter || foldSearch(tab.label).includes(foldedFilter) || tab.id.includes(foldedFilter)
      const count = hitCounts.get(tab.id) || 0
      if (foldedFilter && !labelMatch && !count) continue
      if (tab.group !== group) {
        group = tab.group
        if (group) {
          html += `<div class="set-group-label">${esc(group)}</div>`
        }
      }
      const isActive = !navFilter && state.ui.settingsTab === tab.id
      html += `<button type="button" class="set-nav-item${isActive ? ' active' : ''}" data-tab="${tab.id}">
        <span class="set-badge ${tab.badge || 'slate'}">${icon(tab.icon)}</span>
        <span class="truncate grow">${esc(tab.label)}</span>
        ${navFilter && count ? `<span class="set-nav-count num">${esc(fmtNumber(count))}</span>` : ''}
      </button>`
      rendered++
    }
    box.innerHTML = rendered ? html : `<div class="set-group-label">${esc(t('settings.nav.noMatches'))}</div>`

    const [b, f] = shell.querySelectorAll('[data-hist]')
    b.disabled = nav.index <= 0
    f.disabled = nav.index >= nav.stack.length - 1
  }

  function renderBody(back = false) {
    if (!shell) return
    const tab = state.ui.settingsTab
    if (navFilter) {
      crumbCur.textContent = t('settings.search.crumb')
      restoreBtn.classList.add('hidden')
      body.dataset.tab = '__search__'
      body.innerHTML = searchResultsHtml(navFilter)
      body.scrollTop = 0
      return
    }

    crumbCur.textContent = tabLabel(tab)
    const canRestore = Object.hasOwn(TAB_DEFAULTS, tab) && !!state.settings
    restoreBtn.classList.toggle('hidden', !canRestore)
    if (restoreBtn.dataset.armed) {
      delete restoreBtn.dataset.armed
      restoreBtn.classList.remove('is-armed')
      restoreBtn.innerHTML = `${icon('refresh', 'ti-xs')}<span>${esc(t('common.reset'))}</span>`
    }

    const scroll = body.scrollTop
    const keep = body.dataset.tab === tab
    body.dataset.tab = tab

    if (tab === 'general') body.innerHTML = generalHtml()
    else if (tab === 'appearance') body.innerHTML = appearanceHtml()
    else if (tab === 'chat') body.innerHTML = chatHtml()
    else if (tab === 'diffs') body.innerHTML = diffsHtml()
    else if (tab === 'terminal') body.innerHTML = terminalHtml()
    else if (tab === 'shortcuts') body.innerHTML = shortcutsHtml()
    else if (tab === 'providers') body.innerHTML = providersHtml()
    else if (tab === 'agents') body.innerHTML = agentsHtml()
    else if (tab === 'projects') body.innerHTML = projectsHtml()
    else if (tab === 'connections') body.innerHTML = connectionsHtml()
    else if (tab === 'maintenance') body.innerHTML = maintenanceHtml()
    else body.innerHTML = aboutHtml()

    if (keep) {
      body.scrollTop = scroll
    } else {
      body.scrollTop = 0
      body.classList.remove('back')
      body.style.animation = 'none'
      void body.offsetWidth
      body.style.animation = ''
      body.classList.toggle('back', back)
    }

    if (pendingHighlightKey) {
      const k = pendingHighlightKey
      pendingHighlightKey = null
      requestAnimationFrame(() => {
        const target = body.querySelector(`[data-setting-key="${CSS.escape(k)}"]`)
        if (target) {
          target.scrollIntoView({ block: 'center', behavior: 'smooth' })
          target.classList.remove('is-flash')
          void target.offsetWidth
          target.classList.add('is-flash')
        }
      })
    }
  }

  function restoreCurrentTabDefaults() {
    const tab = state.ui.settingsTab
    const fn = TAB_DEFAULTS[tab]
    if (!fn || !state.settings) return
    if (!armed(restoreBtn, `${icon('refresh', 'ti-xs')}<span>${esc(t('common.confirm'))}</span>`)) return
    const patch = fn()
    if (tab === 'appearance') {
      setSidebarGlass({ mode: 'acrylic', tone: 'black', tint: 80 })
    }
    if (tab === 'general') {
      setConfirmDeleteThread(true)
    }
    if (tab === 'agents') {
      customInstructionsDraft = ''
      customInstructionsDirty = false
    }
    saveSettings(patch).then(() => {
      toast(t('settings.toast.restoredDefaults', { tab: tabLabel(tab) }), 'ok')
      renderBody()
    })
  }

  // ═════════ Search Results ═════════
  function searchResultsHtml(q) {
    const hits = matchingEntries(q)
    if (!hits.length) {
      return `<div class="set-search-empty">
        ${icon('search')}
        <div class="set-row-title">${esc(t('settings.search.noResults', { query: bidi(q) }))}</div>
        <div class="set-row-sub">${esc(t('settings.search.hint'))}</div>
      </div>`
    }
    const grouped = new Map()
    for (const h of hits) {
      if (!grouped.has(h.tab)) grouped.set(h.tab, [])
      grouped.get(h.tab).push(h)
    }
    let html = `<p class="set-desc" style="margin-top:6px">${esc(tp('settings.search.resultsCount', hits.length))}</p>`
    for (const [tid, items] of grouped) {
      const meta = TABS.find((tb) => tb.id === tid)
      html += `<h2 class="set-h">${meta ? icon(meta.icon, 'ti-sm') : ''}<span>${esc(meta?.label || tid)}</span></h2>
        <div class="set-card">
          ${items.map((it) => `
            <button type="button" class="set-row set-search-hit" data-search-jump="${esc(it.tab)}" data-jump-key="${esc(it.key)}">
              <div class="grow">
                <div class="set-row-title">${esc(t(it.titleKey))}<span class="set-hit-sec">${esc(t(it.sectionKey))}</span></div>
                <div class="set-row-sub">${esc(t(it.subKey))}</div>
              </div>
              <span class="set-row-ctl">${icon('chevron-right', 'ti-sm')}</span>
            </button>`).join('')}
        </div>`
    }
    return html
  }

  // ═════════ 1. General ═════════
  function generalHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">${esc(t('settings.offline'))}</p>`

    const visibleNav = Array.isArray(s.sidebarNavItems) ? s.sidebarNavItems : ALL_SIDEBAR_NAV_IDS
    const navOnCount = HUB_ITEMS.filter((it) => visibleNav.includes(it.id)).length
    const orderOpt = PROJECT_ORDER_OPTIONS.find((o) => o.value === s.projectOrder) || PROJECT_ORDER_OPTIONS[0]
    const notifPerm = typeof Notification !== 'undefined' ? Notification.permission : 'unsupported'
    const desktopSub = notifPerm === 'denied'
      ? t('settings.general.desktopNotifications.blocked')
      : t('settings.general.desktopNotifications.sub')

    const readyProvs = state.providers.filter((p) => p.enabled && p.available).length
    return `
      <div class="set-card">
        <button type="button" class="set-row set-link-row" data-jump-tab="providers">
          <span class="set-row-ic">${icon('cpu')}</span>
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.links.providers'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.links.providersSub', { ready: fmtNumber(readyProvs), total: fmtNumber(state.providers.length), host: bidi(state.host?.hostname || t('settings.general.links.localHost')) }))}</div>
          </div>
          <span class="set-row-ctl"><span class="set-link-pill">${esc(t('settings.general.links.manage'))}</span>${icon('chevron-right', 'set-row-chev')}</span>
        </button>
        <button type="button" class="set-row set-link-row" data-jump-tab="about">
          <span class="set-row-ic">${icon('info-circle')}</span>
          <div class="grow"><div class="set-row-title">${esc(t('settings.tabs.about'))}</div></div>
          <span class="set-row-ctl">${icon('chevron-right', 'set-row-chev')}</span>
        </button>
        <button type="button" class="set-row set-link-row" data-jump-tab="shortcuts">
          <span class="set-row-ic">${icon('command')}</span>
          <div class="grow"><div class="set-row-title">${esc(t('settings.general.links.shortcuts'))}</div></div>
          <span class="set-row-ctl">${icon('chevron-right', 'set-row-chev')}</span>
        </button>
        <button type="button" class="set-row set-link-row" data-jump-tab="appearance">
          <span class="set-row-ic">${icon('palette')}</span>
          <div class="grow"><div class="set-row-title">${esc(t('settings.general.links.appearance'))}</div></div>
          <span class="set-row-ctl">${icon('chevron-right', 'set-row-chev')}</span>
        </button>
      </div>

      <h2 class="set-h">${esc(t('settings.general.language.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="locale">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.language.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.language.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="locale">
              <span class="label">${esc(localeCurrentLabel(s.locale || 'en'))}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.general.notifications.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="desktopNotifications">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.desktopNotifications.title'))}</div>
            <div class="set-row-sub">${esc(desktopSub)}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.desktopNotifications}" data-g="desktopNotifications" aria-label="${esc(t('settings.general.desktopNotifications.title'))}" ${notifPerm === 'unsupported' ? 'disabled' : ''}></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="inAppNotifications">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.inAppNotifications.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.inAppNotifications.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.inAppNotifications !== false}" data-g="inAppNotifications" aria-label="${esc(t('settings.general.inAppNotifications.title'))}"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.general.sidebar.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="sidebarNavItems">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.sidebarNav.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.sidebarNav.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="sidebarNavItems" aria-haspopup="menu" aria-expanded="false">
              <span class="label">${esc(t('settings.general.sidebarNav.countOn', { on: fmtNumber(navOnCount), total: fmtNumber(HUB_ITEMS.length) }))}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="set-row" data-setting-key="projectOrder">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.projectOrder.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.projectOrder.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="projectOrder">
              <span class="label">${esc(orderOpt.label)}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="set-row" data-setting-key="workingSection">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.workingSection.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.workingSection.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.workingSection !== false}" data-g="workingSection" aria-label="${esc(t('settings.general.workingSection.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="showSettledSection">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.settledSection.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.settledSection.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showSettledSection !== false}" data-g="showSettledSection" aria-label="${esc(t('settings.general.settledSection.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="showHostTelemetry">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.hostTelemetry.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.hostTelemetry.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showHostTelemetry !== false}" data-g="showHostTelemetry" aria-label="${esc(t('settings.general.hostTelemetry.title'))}"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.general.confirmations.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="confirmSettleThread">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.confirmSettle.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.confirmSettle.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.confirmSettleThread}" data-g="confirmSettleThread" aria-label="${esc(t('settings.general.confirmSettle.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="confirmDeleteThread">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.confirmDeleteThread.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.confirmDeleteThread.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.confirmDeleteThread !== false}" data-g="confirmDeleteThread" aria-label="${esc(t('settings.general.confirmDeleteThread.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="confirmDeleteProject">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.confirmDeleteProject.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.confirmDeleteProject.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.confirmDeleteProject !== false}" data-g="confirmDeleteProject" aria-label="${esc(t('settings.general.confirmDeleteProject.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="confirmCloseTerminal">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.general.confirmCloseTerminal.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.general.confirmCloseTerminal.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.confirmCloseTerminal}" data-g="confirmCloseTerminal" aria-label="${esc(t('settings.general.confirmCloseTerminal.title'))}"></button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 2. Appearance & Backgrounds ═════════
  let uploadingBg = false

  function appearanceHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">${esc(t('settings.offline'))}</p>`
    const activePreset = s.backgroundPreset || 'none'
    const placement = s.backgroundPlacement || 'sidebar-header'
    const opacity = Number.isFinite(s.backgroundOpacity) ? s.backgroundOpacity : 85
    const chatFontSize = Number.isFinite(s.chatFontSize) ? s.chatFontSize : 15
    const customUrl = customBgUrl(s)

    const swatchCard = (id, name, bgStyle, bgSize = '') => {
      const sel = activePreset === id
      const styleAttr = id === 'none'
        ? 'background:#0b0b0b'
        : `background-image:${bgStyle};${bgSize ? `background-size:${bgSize};` : 'background-size:cover;'}background-position:center;`
      return `<button type="button" class="bg-swatch${sel ? ' active' : ''}" data-bg-preset="${esc(id)}" aria-pressed="${sel}">
        <span class="bg-thumb" style="${esc(styleAttr)}">
          <img class="bg-thumb-mark" src="/assets/starsides.svg" alt="" />
          ${sel ? `<span class="bg-check">${icon('check', 'ti-xs')}</span>` : ''}
        </span>
        <span class="bg-name truncate">${esc(name)}</span>
      </button>`
    }

    const customTile = customUrl
      ? swatchCard('custom', t('settings.appearance.background.customImage'), `url('${customUrl}')`, 'cover')
      : ''
    const glass = getSidebarGlass()

    return `
      <h2 class="set-h">${esc(t('settings.appearance.typography.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="chatFontSize">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.appearance.chatFontSize.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.appearance.chatFontSize.sub'))}</div>
          </div>
          <div class="set-row-ctl bg-slider-ctl">
            <input type="range" class="bg-slider" data-chat-font min="13" max="18" step="1" value="${chatFontSize}" aria-label="${esc(t('settings.appearance.chatFontSize.title'))}" />
            <span class="bg-slider-val num" data-chat-font-val>${chatFontSize}px</span>
          </div>
        </div>
        <div class="set-row" data-setting-key="compactDensity">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.appearance.density.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.appearance.density.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="${esc(t('settings.appearance.density.title'))}">
              <button type="button" data-g="density" data-v="comfortable" aria-pressed="${!s.compactDensity}">${esc(t('settings.appearance.density.comfortable'))}</button>
              <button type="button" data-g="density" data-v="compact" aria-pressed="${!!s.compactDensity}">${esc(t('settings.appearance.density.compact'))}</button>
            </div>
          </div>
        </div>
        <div class="set-row" data-setting-key="reducedMotion">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.appearance.reducedMotion.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.appearance.reducedMotion.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.reducedMotion}" data-g="reducedMotion" aria-label="${esc(t('settings.appearance.reducedMotion.title'))}"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.appearance.privacy.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="blurEmails">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.appearance.blurEmails.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.appearance.blurEmails.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.blurEmails !== false}" data-g="blurEmails" aria-label="${esc(t('settings.appearance.blurEmails.title'))}"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.appearance.glass.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.appearance.glass.desc'))}</p>
      <div class="set-card" data-setting-key="sidebarGlass">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">${esc(t('settings.appearance.glass.title'))}</div><div class="set-row-sub">${esc(t('settings.appearance.glass.sub'))}</div></div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="${esc(t('settings.appearance.glass.modeAria'))}">
              ${SIDEBAR_GLASS_MODES.map((m) => `<button type="button" data-glass-mode="${m.id}" aria-pressed="${glass.mode === m.id}">${esc(m.label)}</button>`).join('')}
            </div>
          </div>
        </div>
        ${glass.mode !== 'solid' ? `
          <div class="set-row">
            <div class="grow"><div class="set-row-title">${esc(t('settings.appearance.glass.tintTitle'))}</div><div class="set-row-sub">${esc(t('settings.appearance.glass.tintSub'))}</div></div>
            <div class="set-row-ctl">
              <div class="seg" role="group" aria-label="${esc(t('settings.appearance.glass.tintAria'))}">
                ${SIDEBAR_GLASS_TONES.map((tn) => `<button type="button" data-glass-tone="${tn.id}" aria-pressed="${glass.tone === tn.id}">${esc(tn.label)}</button>`).join('')}
              </div>
            </div>
          </div>
          <div class="set-row">
            <div class="grow"><div class="set-row-title">${esc(t('settings.appearance.glass.opacityTitle'))}</div><div class="set-row-sub">${esc(t('settings.appearance.glass.opacitySub'))}</div></div>
            <div class="set-row-ctl bg-slider-ctl">
              <input type="range" class="bg-slider" data-glass-tint min="25" max="94" step="1" value="${glass.tint}" aria-label="${esc(t('settings.appearance.glass.opacityAria'))}" />
              <span class="bg-slider-val num" data-glass-tint-val>${esc(fmtPercent(glass.tint / 100))}</span>
            </div>
          </div>` : ''}
      </div>

      <h2 class="set-h">${esc(t('settings.appearance.background.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.appearance.background.desc'))}</p>
      <div class="set-card" data-setting-key="backgroundPreset">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">${esc(t('settings.appearance.background.placementTitle'))}</div><div class="set-row-sub">${esc(t('settings.appearance.background.placementSub'))}</div></div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="${esc(t('settings.appearance.background.placementAria'))}">
              ${BACKGROUND_PLACEMENTS.map((p) => `<button type="button" data-bg-place="${p.id}" aria-pressed="${placement === p.id}">${esc(p.label)}</button>`).join('')}
            </div>
          </div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">${esc(t('settings.appearance.background.intensityTitle'))}</div><div class="set-row-sub">${esc(t('settings.appearance.background.intensitySub'))}</div></div>
          <div class="set-row-ctl bg-slider-ctl">
            <input type="range" class="bg-slider" data-bg-opacity min="15" max="100" step="1" value="${opacity}" aria-label="${esc(t('settings.appearance.background.intensityAria'))}" />
            <span class="bg-slider-val num" data-bg-opacity-val>${esc(fmtPercent(opacity / 100))}</span>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.appearance.upload.heading'))}</h2>
      <div class="set-card">
        <div class="bg-upload" data-bg-drop>
          <input type="file" class="sr-only" id="bg-file-input" data-bg-file accept="image/png,image/jpeg,image/webp,image/gif,image/avif" />
          ${customUrl ? `<span class="bg-upload-thumb" style="background-image:url('${esc(customUrl)}')"></span>` : `<span class="bg-upload-icon">${icon('palette')}</span>`}
          <div class="grow">
            <div class="set-row-title">${esc(uploadingBg ? t('settings.appearance.upload.uploading') : customUrl ? t('settings.appearance.upload.saved') : t('settings.appearance.upload.drop'))}</div>
            <div class="set-row-sub">${esc(t('settings.appearance.upload.formats', { size: fmtBytes(16 * 1024 * 1024) }))}</div>
          </div>
          <div class="set-row-ctl">
            ${customUrl ? `<button type="button" class="btn sm btn-danger" data-bg-remove ${uploadingBg ? 'disabled' : ''}>${icon('trash')}${esc(t('common.remove'))}</button>` : ''}
            <label for="bg-file-input" class="btn sm btn-light${uploadingBg ? ' disabled' : ''}">${icon('plus')}${esc(customUrl ? t('settings.appearance.upload.replace') : t('settings.appearance.upload.choose'))}</label>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.appearance.presets.heading'))}</h2>
      <div class="bg-grid">
        ${customTile}
        ${BACKGROUND_PRESETS.map((p) => swatchCard(p.id, p.name, p.css, p.size || '100% 100%')).join('')}
      </div>`
  }

  async function handleBackgroundUpload(file) {
    if (!file || uploadingBg) return
    if (file.size > 16 * 1024 * 1024) {
      toast(t('settings.appearance.upload.tooLarge', { size: fmtBytes(16 * 1024 * 1024) }), 'error')
      return
    }
    uploadingBg = true
    renderBody()
    try {
      const saved = await api.uploadBackground(file)
      if (saved) {
        state.settings = saved
        applyAppearance(saved)
      }
      toast(t('settings.appearance.upload.applied'), 'ok')
    } catch (err) {
      toast(t('settings.appearance.upload.failed', { error: bidi(err.message) }), 'error')
    } finally {
      uploadingBg = false
      renderBody()
    }
  }

  // ═════════ 3. Chat ═════════
  function chatHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">${esc(t('settings.offline'))}</p>`
    const sendKey = s.sendKey === 'mod-enter' ? 'mod-enter' : 'enter'
    return `
      <h2 class="set-h">${esc(t('settings.chat.composer.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="sendKey">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.chat.sendKey.title'))}</div>
            <div class="set-row-sub">${esc(sendKey === 'mod-enter' ? t('settings.chat.sendKey.subModEnter') : t('settings.chat.sendKey.subEnter'))}</div>
          </div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="${esc(t('settings.chat.sendKey.title'))}">
              <button type="button" data-g="sendKey" data-v="enter" aria-pressed="${sendKey === 'enter'}">${esc(t('settings.keys.enter'))}</button>
              <button type="button" data-g="sendKey" data-v="mod-enter" aria-pressed="${sendKey === 'mod-enter'}">${esc(t('settings.keys.ctrlEnter'))}</button>
            </div>
          </div>
        </div>
        <div class="set-row" data-setting-key="showContextRing">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.chat.contextRing.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.chat.contextRing.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showContextRing !== false}" data-g="showContextRing" aria-label="${esc(t('settings.chat.contextRing.title'))}"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.chat.messages.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="expandWorkByDefault">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.chat.expandWork.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.chat.expandWork.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.expandWorkByDefault}" data-g="expandWorkByDefault" aria-label="${esc(t('settings.chat.expandWork.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="showMessageMeta">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.chat.messageMeta.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.chat.messageMeta.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showMessageMeta !== false}" data-g="showMessageMeta" aria-label="${esc(t('settings.chat.messageMeta.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="showTimestamps">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.chat.timestamps.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.chat.timestamps.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showTimestamps !== false}" data-g="showTimestamps" aria-label="${esc(t('settings.chat.timestamps.title'))}"></button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 4. Diffs & Git ═════════
  function diffsHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">${esc(t('settings.offline'))}</p>`
    return `
      <h2 class="set-h">${esc(t('settings.diffs.checkpoints.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.diffs.checkpoints.desc'))}</p>
      <div class="set-card">
        <div class="set-row" data-setting-key="autoCheckpoints">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.diffs.autoCheckpoints.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.diffs.autoCheckpoints.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.autoCheckpoints !== false}" data-g="autoCheckpoints" aria-label="${esc(t('settings.diffs.autoCheckpoints.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="defaultWorktree">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.diffs.defaultWorktree.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.diffs.defaultWorktree.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.defaultWorktree}" data-g="defaultWorktree" aria-label="${esc(t('settings.diffs.defaultWorktree.title'))}"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.diffs.viewer.heading'))}</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="autoOpenDiffOnFinish">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.diffs.autoOpenDiff.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.diffs.autoOpenDiff.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.autoOpenDiffOnFinish}" data-g="autoOpenDiffOnFinish" aria-label="${esc(t('settings.diffs.autoOpenDiff.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="diffWrapLines">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.diffs.wrapLines.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.diffs.wrapLines.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.diffWrapLines}" data-g="diffWrapLines" aria-label="${esc(t('settings.diffs.wrapLines.title'))}"></button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 5. Terminal ═════════
  function terminalHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">${esc(t('settings.offline'))}</p>`
    const shellId = s.terminalDefaultShell || ''
    const matchedShell = shellId ? availableShells.find((x) => x.id === shellId) : null
    const shellLabel = shellId
      ? (matchedShell ? shellDisplayLabel(matchedShell) : shellId)
      : t('settings.terminal.defaultShell.auto')
    const fontSize = Number.isFinite(s.terminalFontSize) ? s.terminalFontSize : 13
    const cursorStyle = s.terminalCursorStyle || 'bar'
    const scrollback = Number(s.terminalScrollback) || 5000
    const sbLabel = SCROLLBACK_OPTIONS.find((o) => Number(o.value) === scrollback)?.label || tp('settings.terminal.scrollback.lines', scrollback)

    return `
      <h2 class="set-h">${esc(t('settings.terminal.shell.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.terminal.shell.desc'))}</p>
      <div class="set-card">
        <div class="set-row" data-setting-key="terminalDefaultShell">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.terminal.defaultShell.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.terminal.defaultShell.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="terminalDefaultShell">
              <span class="label">${esc(shellLabel)}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="set-row" data-setting-key="terminalFontSize">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.terminal.fontSize.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.terminal.fontSize.sub'))}</div>
          </div>
          <div class="set-row-ctl bg-slider-ctl">
            <input type="range" class="bg-slider" data-term-font min="11" max="18" step="1" value="${fontSize}" aria-label="${esc(t('settings.terminal.fontSize.aria'))}" />
            <span class="bg-slider-val num" data-term-font-val>${fontSize}px</span>
          </div>
        </div>
        <div class="set-row" data-setting-key="terminalCursorStyle">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.terminal.cursorStyle.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.terminal.cursorStyle.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="${esc(t('settings.terminal.cursorStyle.aria'))}">
              <button type="button" data-g="terminalCursorStyle" data-v="bar" aria-pressed="${cursorStyle === 'bar'}">${esc(t('settings.terminal.cursorStyle.bar'))}</button>
              <button type="button" data-g="terminalCursorStyle" data-v="block" aria-pressed="${cursorStyle === 'block'}">${esc(t('settings.terminal.cursorStyle.block'))}</button>
              <button type="button" data-g="terminalCursorStyle" data-v="underline" aria-pressed="${cursorStyle === 'underline'}">${esc(t('settings.terminal.cursorStyle.underline'))}</button>
            </div>
          </div>
        </div>
        <div class="set-row" data-setting-key="terminalCursorBlink">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.terminal.cursorBlink.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.terminal.cursorBlink.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.terminalCursorBlink !== false}" data-g="terminalCursorBlink" aria-label="${esc(t('settings.terminal.cursorBlink.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="terminalScrollback">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.terminal.scrollback.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.terminal.scrollback.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="terminalScrollback">
              <span class="label">${esc(sbLabel)}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 6. Keybindings ═════════
  function shortcutsHtml() {
    const modEnter = state.settings?.sendKey === 'mod-enter'
    const kCtrl = t('settings.keys.ctrl')
    const kShift = t('settings.keys.shift')
    const kAlt = t('settings.keys.alt')
    const kEnter = t('settings.keys.enter')
    const kEsc = t('settings.keys.esc')
    const kLeft = t('settings.keys.left')
    const kRight = t('settings.keys.right')
    const groups = [
      {
        title: t('settings.shortcuts.groups.navigation'),
        rows: [
          [t('settings.shortcuts.commandPalette'), [kCtrl, 'K']],
          [t('settings.shortcuts.focusSidebarSearch'), [kCtrl, kShift, 'F']],
          [t('settings.shortcuts.navBack'), [kAlt, kLeft]],
          [t('settings.shortcuts.navForward'), [kAlt, kRight]],
          [t('settings.shortcuts.closePopover'), [kEsc]],
        ],
      },
      {
        title: t('settings.shortcuts.groups.chat'),
        rows: [
          [t('settings.shortcuts.sendMessage'), modEnter ? [kCtrl, kEnter] : [kEnter]],
          [t('settings.shortcuts.newLine'), modEnter ? [kEnter] : [kShift, kEnter]],
          [t('settings.shortcuts.renameThread'), [t('settings.shortcuts.doubleClickTitle')]],
        ],
      },
      {
        title: t('settings.shortcuts.groups.terminal'),
        rows: [
          [t('settings.shortcuts.toggleTerminal'), [kCtrl, '`']],
          [t('settings.shortcuts.clearTerminal'), [kCtrl, 'L']],
          [t('settings.shortcuts.copySelection'), [kCtrl, kShift, 'C']],
          [t('settings.shortcuts.focusSettingsSearch'), ['/']],
        ],
      },
    ]
    return groups.map((g) => `
      <h2 class="set-h">${esc(g.title)}</h2>
      <div class="set-card" data-setting-key="keybindings">
        ${g.rows.map(([label, keys]) => `
          <div class="set-row" style="min-height:46px">
            <div class="kbd-row grow">
              <span>${esc(label)}</span>
              <span class="kbd-keys" dir="ltr">${keys.map((k) => `<span class="kbd-hint">${esc(k)}</span>`).join('')}</span>
            </div>
          </div>`).join('')}
      </div>`).join('')
  }

  // ═════════ 7. Providers & Models ═════════
  function providerTileIcon(kind) {
    if (kind === 'acp-stdio') return 'puzzle'
    if (!isHttp(kind)) return 'terminal-2'
    return kind === 'openai-compatible' ? 'cloud' : 'sparkles'
  }

  function providerSubHtml(p) {
    const accounts = Array.isArray(p.accounts) ? p.accounts : []
    const active = accounts.find((a) => a.active) || accounts[0] || null
    const modelStr = tp('settings.providers.modelCount', p.models.length)

    if (p.enabled && active) {
      const parts = []
      const plan = (active.planLabel || '').trim()
      const email = (active.email || '').trim()
      if (plan) parts.push(esc(plan))
      if (email) {
        parts.push(emailBlurHtml(email))
      } else if (active.username) {
        parts.push(esc(`@${active.username}`))
      } else {
        const cleanName = cleanAccountText(active.displayName)
        if (cleanName && cleanName.toLowerCase() !== plan.toLowerCase() && cleanName.toLowerCase() !== p.name.toLowerCase()) {
          parts.push(maskEmailsHtml(cleanName))
        }
      }
      parts.push(esc(modelStr))
      if (p.quotaPercent != null) parts.push(esc(t('settings.providers.quotaLeft', { percent: fmtPercent(Number(p.quotaPercent) / 100) })))
      return parts.join('<span class="prov-sep" aria-hidden="true">·</span>')
    }

    const parts = [esc(kindInfo(p.kind).label), esc(modelStr)]
    const detail = cleanAccountText(p.statusDetail)
    if (detail && detail.toLowerCase() !== 'disabled') {
      parts.push(maskEmailsHtml(detail))
    }
    return parts.join('<span class="prov-sep" aria-hidden="true">·</span>')
  }

  function providersHtml() {
    const list = state.providers
    let html = `<h2 class="set-h" data-setting-key="providersList"><span class="grow">${esc(t('settings.tabs.providers'))}</span>
      ${editor && !editor.id ? '' : `<span class="set-h-actions"><button type="button" class="btn sm btn-light" data-p="catalog">${icon('plus')}${esc(t('settings.providers.add'))}</button><button type="button" class="btn sm btn-quiet" data-p="new">${icon('plus')}${esc(t('settings.providers.addCustom'))}</button></span>`}</h2>
      <p class="set-desc">${esc(t('settings.providers.desc'))}</p>`

    if (editor && !editor.id) html += `<div class="set-card">${editorHtml()}</div>`

    if (!list.length) {
      html += `<div class="set-card"><div class="set-row"><span class="grow set-row-sub" style="white-space:normal">${esc(t('settings.providers.empty'))}</span></div></div>`
    }
    for (const p of list) {
      const st = providerStatus(p)
      const bill = billingMeta(p.billingSource)
      const editing = editor && editor.id === p.id
      const busy = authBusy.has(p.id)
      const accounts = Array.isArray(p.accounts) ? p.accounts : []
      const hasAccounts = accounts.length > 0
      const activeAcct = accounts.find((a) => a.active) || accounts[0] || null
      const hasMethods = Array.isArray(p.authMethods) && p.authMethods.length > 0
      const acctExpanded = !editing && p.enabled && hasAccounts && expandedAccounts.has(p.id)
      const isExpired = p.enabled && (p.authState === 'expired' || activeAcct?.status === 'expired')

      let quickAuth = ''
      if (!editing && p.enabled && hasMethods) {
        if (p.authState === 'pending') {
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="connect" ${busy ? 'disabled' : ''}>${icon('world')}${esc(t('settings.providers.auth.continueSignIn'))}</button><button type="button" class="btn sm btn-ghost" data-p="login-cancel" ${busy ? 'disabled' : ''}>${esc(t('common.cancel'))}</button>`
        } else if (isExpired) {
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="reconnect" ${busy ? 'disabled' : ''}>${icon('refresh')}${esc(t('settings.providers.auth.reconnect'))}</button>`
        } else if (!hasAccounts && (p.authState === 'signed-out' || !p.available)) {
          const primaryLabel = p.kind === 'antigravity-cli'
            ? t('settings.providers.auth.continueWith', { provider: 'Google' })
            : p.kind === 'claude-cli'
              ? t('settings.providers.auth.continueWith', { provider: 'Claude' })
              : p.kind === 'codex-cli'
                ? t('settings.providers.auth.continueWith', { provider: 'ChatGPT' })
                : t('settings.providers.auth.connect')
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="connect" ${busy ? 'disabled' : ''}>${esc(primaryLabel)}</button>`
        } else if (hasAccounts) {
          quickAuth = `<button type="button" class="btn sm btn-ghost prov-acct-toggle${acctExpanded ? ' is-open' : ''}" data-p="acct-toggle" aria-expanded="${acctExpanded}" title="${esc(t('settings.providers.account.manageTitle'))}"><span>${esc(t('settings.providers.account.toggle'))}</span>${icon('chevron-down', 'ti-xs')}</button>`
        }
      }

      const expiredBanner = !editing && !acctExpanded && isExpired && activeAcct?.statusDetail
        ? `<div class="prov-inline-alert danger">${icon('alert-triangle', 'ti-xs')}<span>${maskEmailsHtml(activeAcct.statusDetail)}</span></div>`
        : ''
      const accountCard = acctExpanded
        ? renderAccountCardHtml(p, { busyId: busy ? p.id : null })
        : ''

      html += `<div class="set-card prov-card${acctExpanded || editing ? ' is-expanded' : ''}" data-pid="${esc(p.id)}">
        <div class="set-row">
          <span class="prov-tile">${providerLogoHtml(p, providerTileIcon(p.kind), 'brand-logo-lg')}</span>
          <div class="grow min-w-0">
            <div class="set-row-title">
              <span class="truncate">${esc(p.name)}</span>
              <span class="badge ${st.cls}" data-prov-badge>${esc(st.label)}</span>
              ${p.enabled ? `<span class="billing-pill sm ${bill.cls}" title="${esc(bill.desc)}">${esc(bill.label)}</span>` : ''}
            </div>
            <div class="set-row-sub prov-sub-line" data-prov-sub title="${esc(redactEmailsPlain(cleanAccountText(p.statusDetail || '')))}">${providerSubHtml(p)}</div>
          </div>
          <div class="set-row-ctl">
            ${quickAuth}
            <button type="button" class="btn sm btn-ghost" data-p="edit">${esc(editing ? t('common.close') : t('common.edit'))}</button>
            <button type="button" class="switch" role="switch" aria-checked="${p.enabled}" aria-label="${esc(t('settings.providers.enableAria', { name: p.name }))}" data-p="toggle"></button>
          </div>
        </div>
        ${expiredBanner}
        ${accountCard}
        ${editing ? editorHtml() : ''}
      </div>`
    }
    return html
  }

  function authPanelHtml(p, kind) {
    const am = authMeta(kind)
    if (!am) return ''
    if (!p) {
      return `<div class="prov-auth" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title">${esc(am.signedOutTitle)}</div>
          <div class="prov-auth-sub">${esc(t('settings.providers.auth.saveFirst'))}</div>
        </div>
      </div>`
    }
    if (!p.authSupported) {
      return `<div class="prov-auth" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title">${esc(t('settings.providers.auth.cliMissingTitle'))}</div>
          <div class="prov-auth-sub">${esc(t('settings.providers.auth.cliMissingSub'))}</div>
        </div>
      </div>`
    }
    const busy = authBusy.has(p.id)
    if (p.authState === 'signed-in') {
      return `<div class="prov-auth ok" data-prov-auth>
        <span class="prov-auth-icon ok">${icon('circle-check')}</span>
        <div class="grow">
          <div class="prov-auth-title">${esc(am.signedInTitle)}</div>
          <div class="prov-auth-sub">${maskEmailsHtml(cleanAccountText(p.authAccount || t('settings.providers.auth.activeSession')))}</div>
        </div>
        <div class="prov-auth-actions">
          <button type="button" class="btn sm" data-p="login" ${busy ? 'disabled' : ''}>${esc(t('settings.providers.auth.switchAccount'))}</button>
          <button type="button" class="btn sm btn-ghost" data-p="logout" ${busy ? 'disabled' : ''}>${esc(t('settings.providers.auth.signOut'))}</button>
        </div>
      </div>`
    }
    if (p.authState === 'pending') {
      return `<div class="prov-auth pending" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title shimmer-text">${esc(am.pendingTitle)}</div>
          <div class="prov-auth-sub">${esc(am.pendingSub)}</div>
        </div>
        <div class="prov-auth-actions">
          ${p.authUrl ? `<a class="btn sm btn-light" href="${esc(p.authUrl)}" target="_blank" rel="noopener noreferrer">${icon('world')}${esc(t('settings.providers.auth.openSignInPage'))}</a>` : ''}
          <button type="button" class="btn sm" data-p="auth-check" ${busy ? 'disabled' : ''} title="${esc(t('settings.providers.auth.recheckTitle'))}">${icon('refresh')}${esc(t('settings.providers.auth.check'))}</button>
          <button type="button" class="btn sm btn-ghost" data-p="login-cancel" ${busy ? 'disabled' : ''}>${esc(t('common.cancel'))}</button>
        </div>
      </div>`
    }
    return `<div class="prov-auth warn" data-prov-auth>
      <img class="brand-logo" src="${am.logo}" alt="" />
      <div class="grow">
        <div class="prov-auth-title">${esc(am.signedOutTitle)}</div>
        <div class="prov-auth-sub">${esc(am.signedOutSub)}</div>
      </div>
      <div class="prov-auth-actions">
        <button type="button" class="btn sm btn-light" data-p="login" ${busy ? 'disabled' : ''}><img class="brand-logo brand-logo-xs${am.invertOnLight ? ' logo-on-light' : ''}" src="${am.logo}" alt="" />${esc(busy ? t('settings.providers.auth.opening') : am.btn)}</button>
        <button type="button" class="icon-btn sm" data-p="auth-check" ${busy ? 'disabled' : ''} title="${esc(t('settings.providers.auth.refreshStatus'))}" aria-label="${esc(t('settings.providers.auth.refreshStatus'))}">${icon('refresh')}</button>
      </div>
    </div>`
  }

  function editorFrom(p) {
    if (!p) {
      const k = PROVIDER_KINDS[0]
      return { id: null, kind: k.value, name: '', baseUrl: k.url, apiKey: '', command: '', args: '', models: [], modelsText: '', fetched: null, selected: new Set(), test: null, busy: false, enabled: true }
    }
    return {
      id: p.id, kind: p.kind, name: p.name, baseUrl: p.baseUrl || '', apiKey: '', command: p.command || '', args: (p.args || []).join(' '),
      models: p.models.slice(), modelsText: p.models.map((m) => m.id).join(', '), fetched: null, selected: new Set(), test: null, busy: false,
      hasApiKey: p.hasApiKey, enabled: p.enabled,
    }
  }

  function editorHtml() {
    const e = editor
    const k = kindInfo(e.kind)
    const http = isHttp(e.kind)
    const liveProv = e.id ? providerById(e.id) : null
    const acctBlock = liveProv && liveProv.accounts?.length
      ? renderAccountCardHtml(liveProv, { busyId: authBusy.has(liveProv.id) ? liveProv.id : null })
      : liveProv && liveProv.authMethods?.length
        ? `<div class="prov-auth warn" data-prov-auth>
            ${providerLogoHtml(liveProv, providerTileIcon(liveProv.kind), 'brand-logo')}
            <div class="grow">
              <div class="prov-auth-title">${esc(t('settings.providers.auth.connectName', { name: liveProv.name }))}</div>
              <div class="prov-auth-sub">${esc(liveProv.authLimitation || t('settings.providers.auth.chooseMethod'))}</div>
            </div>
            <div class="prov-auth-actions">
              <button type="button" class="btn sm btn-light" data-p="connect">${esc(t('settings.providers.auth.connectEllipsis'))}</button>
            </div>
          </div>`
        : (!http ? authPanelHtml(liveProv, e.kind) : '')
    return `<form class="prov-form" data-editor autocomplete="off">
      ${acctBlock}
      <div class="form-grid">
        <div class="field">
          <span class="field-label">${esc(t('settings.providers.editor.kind'))}</span>
          <button type="button" class="dropdown-btn" data-p="kind"><span class="label">${esc(k.label)}</span>${icon('chevron-down')}</button>
        </div>
        <div class="field">
          <label for="pf-name">${esc(t('settings.providers.editor.name'))}</label>
          <input id="pf-name" class="input" dir="auto" data-f="name" value="${esc(e.name)}" placeholder="${esc(k.label)}" spellcheck="false" />
        </div>
        ${http ? `
        <div class="field span-2">
          <label for="pf-url">${esc(t('settings.providers.editor.baseUrl'))}</label>
          <input id="pf-url" class="input mono" dir="ltr" data-f="baseUrl" value="${esc(e.baseUrl)}" placeholder="${esc(k.url)}" spellcheck="false" />
          <span class="field-hint">${esc(k.sub)}</span>
        </div>
        <div class="field span-2">
          <label for="pf-key">${esc(t('settings.providers.editor.apiKey'))}</label>
          <input id="pf-key" class="input mono" dir="ltr" type="password" data-f="apiKey" value="${esc(e.apiKey)}" placeholder="${esc(e.hasApiKey ? t('settings.providers.editor.apiKeyStored') : 'sk-…')}" spellcheck="false" autocomplete="new-password" />
        </div>` : `
        <div class="field">
          <label for="pf-cmd">${esc(t('settings.providers.editor.command'))}</label>
          <input id="pf-cmd" class="input mono" dir="ltr" data-f="command" value="${esc(e.command)}" placeholder="${esc(k.cli || '')}" spellcheck="false" />
        </div>
        <div class="field">
          <label for="pf-args">${esc(t('settings.providers.editor.args'))}</label>
          <input id="pf-args" class="input mono" dir="ltr" data-f="args" value="${esc(e.args)}" placeholder="${esc(t('settings.providers.editor.argsPlaceholder'))}" spellcheck="false" />
        </div>
        <div class="field span-2"><span class="field-hint">${esc(t('settings.providers.editor.cliHint', { sub: k.sub }))}</span></div>`}
        <div class="field span-2">
          <label for="pf-models">${esc(t('settings.providers.editor.models'))}</label>
          <input id="pf-models" class="input mono" dir="ltr" data-f="modelsText" value="${esc(e.modelsText)}" placeholder="model-a, model-b" spellcheck="false" />
          <span class="field-hint">${esc(t('settings.providers.editor.modelsHint'))}</span>
        </div>
        ${e.fetched ? `<div class="field span-2">
          <span class="field-label">${esc(t('settings.providers.editor.discovered', { selected: fmtNumber(e.selected.size), total: fmtNumber(e.fetched.length) }))}</span>
          <div class="model-pills">${e.fetched.map((m) => `<button type="button" class="model-pill" data-model="${esc(m.id)}" aria-pressed="${e.selected.has(m.id)}">${modelLogoHtml(m.id, m.label, e, 'brand-logo-xs')}<span dir="ltr">${esc(m.label && m.label !== m.id ? m.label : m.id)}</span></button>`).join('')}</div>
        </div>` : ''}
      </div>
      ${e.test ? `<div class="test-result ${e.test.ok ? 'ok' : 'bad'}">${icon(e.test.ok ? 'circle-check' : 'alert-triangle')}<span>${esc(e.test.detail || (e.test.ok ? t('settings.providers.editor.testOk') : t('settings.providers.editor.testFailed')))}</span></div>` : ''}
      <div class="prov-form-actions">
        <button type="button" class="btn sm" data-p="test" ${e.busy ? 'disabled' : ''}>${icon('refresh')}${esc(e.busy === 'test' ? t('settings.providers.editor.testing') : t('settings.providers.editor.testFetch'))}</button>
        <span class="grow"></span>
        ${e.id ? `<button type="button" class="btn sm btn-danger" data-p="delete">${icon('trash')}${esc(t('common.delete'))}</button>` : ''}
        <button type="button" class="btn sm btn-ghost" data-p="cancel">${esc(t('common.cancel'))}</button>
        <button type="button" class="btn sm btn-light" data-p="save" ${e.busy ? 'disabled' : ''}>${icon('device-floppy')}${esc(e.busy === 'save' ? t('common.saving') : t('common.save'))}</button>
      </div>
    </form>`
  }

  function parseModels(e) {
    const ids = e.modelsText.split(/[,\n]/).map((s) => s.trim()).filter(Boolean)
    const known = new Map([...(e.models || []), ...(e.fetched || [])].map((m) => [m.id, m]))
    const seen = new Set()
    const out = []
    for (const id of ids) {
      if (seen.has(id)) continue
      seen.add(id)
      out.push(known.get(id) || { id, label: id, contextWindow: null, inputCostPerM: null, outputCostPerM: null, effortLevels: [], defaultEffort: null })
    }
    return out
  }

  function upsertBody(e) {
    const http = isHttp(e.kind)
    const k = kindInfo(e.kind)
    return {
      id: e.id || null,
      name: e.name.trim() || k.label,
      kind: e.kind,
      enabled: e.enabled !== false,
      baseUrl: http ? (e.baseUrl.trim() || k.url) : null,
      apiKey: http && e.apiKey.trim() ? e.apiKey.trim() : null,
      command: !http && e.command.trim() ? e.command.trim() : null,
      args: !http && e.args.trim() ? e.args.trim().split(/\s+/) : [],
      models: parseModels(e),
    }
  }

  async function saveEditor({ keepOpen = false } = {}) {
    const e = editor
    e.busy = 'save'
    renderBody()
    try {
      const view = await api.upsertProvider(upsertBody(e))
      if (view) {
        const i = state.providers.findIndex((p) => p.id === view.id)
        if (i >= 0) state.providers[i] = view
        else state.providers.push(view)
        e.id = view.id
        e.hasApiKey = view.hasApiKey
        e.apiKey = ''
        e.models = view.models
      }
      e.busy = false
      if (!keepOpen) {
        editor = null
        toast(view?.name ? t('settings.providers.toast.saved', { name: bidi(view.name) }) : t('settings.providers.toast.savedGeneric'), 'ok')
      }
      renderBody()
      return view
    } catch (err) {
      e.busy = false
      e.test = { ok: false, detail: err.message }
      renderBody()
      return null
    }
  }

  async function testEditor() {
    const e = editor
    const view = await saveEditor({ keepOpen: true })
    if (!view) return
    e.busy = 'test'
    renderBody()
    try {
      const res = await api.testProvider(view.id)
      e.test = { ok: !!res?.ok, detail: res?.detail || '' }
      if (res?.models && res.models.length) {
        e.fetched = res.models
        const current = new Set(parseModels(e).map((m) => m.id))
        e.selected = new Set(current.size ? res.models.filter((m) => current.has(m.id)).map((m) => m.id) : res.models.map((m) => m.id))
        if (!e.selected.size) e.selected = new Set(res.models.map((m) => m.id))
        e.modelsText = [...e.selected].join(', ')
      }
    } catch (err) {
      e.test = { ok: false, detail: err.message }
    }
    e.busy = false
    renderBody()
  }

  async function toggleProvider(p, btn) {
    const next = !p.enabled
    btn.setAttribute('aria-checked', String(next))
    try {
      const view = await api.upsertProvider({
        id: p.id, name: p.name, kind: p.kind, enabled: next, baseUrl: p.baseUrl ?? null, apiKey: null,
        command: p.command ?? null, args: p.args || [], models: p.models,
      })
      if (view) {
        const i = state.providers.findIndex((x) => x.id === view.id)
        if (i >= 0) state.providers[i] = view
      }
      renderBody()
    } catch (err) {
      btn.setAttribute('aria-checked', String(p.enabled))
      toast(t('settings.providers.toast.updateFailed', { name: bidi(p.name), error: bidi(err.message) }), 'error')
    }
  }

  // ═════════ 8. Defaults & safety (Agents) ═════════
  function agentsHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">${esc(t('settings.offline'))}</p>`
    const prov = providerById(s.defaultProviderId)
    const model = prov?.models.find((m) => m.id === s.defaultModelId)
    const levels = model?.effortLevels?.length ? model.effortLevels : EFFORTS
    const instrVal = customInstructionsDraft !== null ? customInstructionsDraft : (s.customInstructions || '')
    const instrCountStr = tp('settings.agents.instructions.chars', instrVal.trim().length)
      + (customInstructionsDirty ? ` · ${t('settings.agents.instructions.unsaved')}` : '')

    return `
      <h2 class="set-h">${esc(t('settings.agents.newThread.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.agents.newThread.desc'))}</p>
      <div class="set-card" data-setting-key="defaultProviderId">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">${esc(t('settings.agents.provider.title'))}</div><div class="set-row-sub">${esc(t('settings.agents.provider.sub'))}</div></div>
          <div class="set-row-ctl"><button type="button" class="dropdown-btn" data-g="provider"><span class="label">${esc(prov?.name || s.defaultProviderId || t('settings.agents.provider.choose'))}</span>${icon('chevron-down')}</button></div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">${esc(t('settings.agents.model.title'))}</div><div class="set-row-sub" dir="ltr">${esc(s.defaultModelId || '')}</div></div>
          <div class="set-row-ctl"><button type="button" class="dropdown-btn" data-g="model"><span class="label">${esc(model?.label || s.defaultModelId || t('settings.agents.model.choose'))}</span>${icon('chevron-down')}</button></div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">${esc(t('settings.agents.effort.title'))}</div><div class="set-row-sub">${esc(t('settings.agents.effort.sub'))}</div></div>
          <div class="set-row-ctl"><div class="seg" role="group" aria-label="${esc(t('settings.agents.effort.title'))}">${levels.map((l) => `<button type="button" data-g="effort" data-v="${esc(l)}" aria-pressed="${s.defaultEffort === l}">${esc(effortLabel(l))}</button>`).join('')}</div></div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.agents.permissions.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.agents.permissions.desc'))}</p>
      <div class="set-card">
        <div class="set-row" data-setting-key="defaultPermissionMode">
          <div class="grow"><div class="set-row-title">${esc(t('settings.agents.permissionMode.title'))}</div></div>
          <div class="set-row-ctl"><div class="seg" role="group" aria-label="${esc(t('settings.agents.permissionMode.title'))}">${PERMISSION_MODES.map((m) => `<button type="button" data-g="perm" data-v="${m}" aria-pressed="${s.defaultPermissionMode === m}">${esc(permissionLabel(m))}</button>`).join('')}</div></div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.agents.instructions.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.agents.instructions.desc'))}</p>
      <div class="set-card">
        <div class="set-row stack" data-setting-key="customInstructions">
          <textarea class="textarea set-instructions" dir="auto" data-custom-instr rows="4" placeholder="${esc(t('settings.agents.instructions.placeholder'))}" spellcheck="true">${esc(instrVal)}</textarea>
          <div class="set-instr-bar">
            <span class="set-row-sub num" data-instr-count>${esc(instrCountStr)}</span>
            <span class="grow"></span>
            ${instrVal ? `<button type="button" class="btn sm btn-ghost" data-g="clearInstructions">${esc(t('common.clear'))}</button>` : ''}
            <button type="button" class="btn sm btn-light" data-g="saveInstructions" ${customInstructionsDirty ? '' : 'disabled'}>${icon('device-floppy')}${esc(t('settings.agents.instructions.save'))}</button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 9. Projects ═════════
  function projectsHtml() {
    const projects = state.projects || []
    return `
      <h2 class="set-h" data-setting-key="projectsList">
        <span class="grow">${esc(t('settings.tabs.projects'))}</span>
        <span class="set-h-actions">
          <button type="button" class="btn sm btn-light" data-proj="add">${icon('folder-plus')}${esc(t('settings.projects.add'))}</button>
        </span>
      </h2>
      <p class="set-desc">${esc(t('settings.projects.desc'))}</p>
      ${projects.length ? `<div class="set-card">
        ${projects.map((p) => {
          const threadsCount = state.threads.filter((th) => th.projectId === p.id && th.status !== 'settled').length
          const scriptsCount = (p.scripts || []).length
          const hasImg = isImageProjectIcon(p.icon)
          return `<div class="set-row" data-proj-id="${esc(p.id)}">
            <span class="proj-tile${hasImg ? ' has-img' : ''}">${projectTileHtml(p)}</span>
            <div class="grow min-w-0">
              <div class="set-row-title">
                <span class="truncate" dir="auto">${esc(p.name)}</span>
                <span class="badge">${esc(tp('settings.projects.threadCount', threadsCount))}</span>
                ${scriptsCount ? `<span class="badge">${esc(tp('settings.projects.scriptCount', scriptsCount))}</span>` : ''}
              </div>
              <div class="set-row-sub mono" dir="ltr" title="${esc(p.path)}">${esc(p.path)}</div>
            </div>
            <div class="set-row-ctl">
              <button type="button" class="icon-btn sm" data-proj="explorer" title="${esc(t('settings.projects.openIn', { app: fileManagerName() }))}" aria-label="${esc(t('settings.projects.openFolder'))}">${icon('folder-open')}</button>
              <button type="button" class="btn sm btn-ghost" data-proj="edit">${esc(t('common.edit'))}</button>
              <button type="button" class="icon-btn sm" data-proj="delete" title="${esc(t('settings.projects.remove'))}" aria-label="${esc(t('settings.projects.remove'))}">${icon('trash')}</button>
            </div>
          </div>`
        }).join('')}
      </div>` : `<div class="set-card"><div class="set-row"><span class="grow set-row-sub" style="white-space:normal">${esc(t('settings.projects.empty', { action: t('settings.projects.add') }))}</span></div></div>`}`
  }

  // ═════════ 10. SSH & remote ═════════
  function connectionsHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">${esc(t('settings.offline'))}</p>`
    const hosts = state.sshHosts || []
    const timeoutSecs = Number(s.sshDefaultTimeoutSecs) || 60
    const timeoutLbl = SSH_TIMEOUT_OPTIONS.find((o) => Number(o.value) === timeoutSecs)?.label || tp('time.seconds', timeoutSecs)

    return `
      <h2 class="set-h">${esc(t('settings.connections.agentAccess.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.connections.agentAccess.desc'))}</p>
      <div class="set-card">
        <div class="set-row" data-setting-key="enableSshTools">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.connections.enableSsh.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.connections.enableSsh.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.enableSshTools !== false}" data-g="enableSshTools" aria-label="${esc(t('settings.connections.enableSsh.title'))}"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="sshDefaultTimeoutSecs">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.connections.sshTimeout.rowTitle'))}</div>
            <div class="set-row-sub">${esc(t('settings.connections.sshTimeout.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="sshDefaultTimeoutSecs">
              <span class="label">${esc(timeoutLbl)}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
      </div>

      <h2 class="set-h">
        <span class="grow">${esc(t('settings.connections.servers.heading'))}</span>
        <span class="set-h-actions">
          <button type="button" class="btn sm btn-light" data-g="openSshHub">${icon('server')}${esc(t('settings.connections.servers.openManager'))}</button>
        </span>
      </h2>
      ${hosts.length ? `<div class="set-card">
        ${hosts.map((h) => `
          <div class="set-row">
            <span class="prov-tile">${icon('server')}</span>
            <div class="grow min-w-0">
              <div class="set-row-title">
                <span class="truncate" dir="auto">${esc(h.name)}</span>
                ${h.lastOs ? `<span class="badge">${esc(h.lastOs)}</span>` : ''}
                ${h.lastPkgManager ? `<span class="badge">${esc(h.lastPkgManager)}</span>` : ''}
              </div>
              <div class="set-row-sub mono" dir="ltr">${esc(`${h.username}@${h.host}:${h.port}`)}${h.defaultPath ? ` · ${esc(h.defaultPath)}` : ''}</div>
            </div>
            <div class="set-row-ctl">
              <span class="badge ${h.hostFingerprint ? 'ok' : ''}">${esc(h.hostFingerprint ? t('settings.connections.servers.verified') : t('settings.connections.servers.unverified'))}</span>
            </div>
          </div>`).join('')}
      </div>` : `<div class="set-card"><div class="set-row"><span class="grow set-row-sub" style="white-space:normal">${esc(t('settings.connections.servers.empty'))}</span></div></div>`}`
  }

  async function checkUpdatesNow(channelOverride = null) {
    if (updateBusy) return
    updateBusy = true
    updateError = ''
    renderBody()
    try {
      const ch = channelOverride || state.settings?.updateChannel || 'stable'
      const res = await api.checkUpdates(ch)
      updateInfo = res
      setAvailableUpdate(res)
      if (res.updateAvailable) {
        toast(t('settings.maintenance.toast.updateAvailable', { version: res.latestVersion || res.latestTag || t('settings.maintenance.update.newBuild') }), 'info', 4000)
      } else if (!res.note) {
        toast(t('settings.maintenance.toast.upToDate', { version: res.currentVersion }), 'ok', 2800)
      }
    } catch (err) {
      updateError = err.message || t('settings.maintenance.update.unreachable')
      toast(t('settings.maintenance.toast.checkFailed', { error: bidi(updateError) }), 'error')
    } finally {
      updateBusy = false
      renderBody()
    }
  }

  async function installUpdateNow() {
    if (updateInstalling) return
    updateInstalling = true
    updateError = ''
    renderBody()
    let relaunching = false
    try {
      const ch = state.settings?.updateChannel || 'stable'
      const res = await api.installUpdate(ch)
      relaunching = !!res?.restarted
      toast(res?.message || t('settings.maintenance.toast.installed'), 'ok', 6000)
    } catch (err) {
      updateError = err.message || t('settings.maintenance.update.installFailed')
      toast(t('settings.maintenance.toast.installFailedWith', { error: bidi(updateError) }), 'error', 5000)
    } finally {
      if (!relaunching) {
        updateInstalling = false
        renderBody()
      }
    }
  }

  async function toggleTelemetryPreview() {
    telemetryPreviewOpen = !telemetryPreviewOpen
    if (telemetryPreviewOpen) {
      try {
        telemetryPreview = await api.telemetryPreview()
      } catch (err) {
        toast(t('settings.maintenance.toast.telemetryPreviewFailed', { error: bidi(err.message) }), 'error')
        telemetryPreviewOpen = false
      }
    }
    renderBody()
  }

  // ═════════ 11. Maintenance ═════════
  function maintenanceHtml() {
    const s = state.settings
    const ready = state.providers.filter((p) => p.enabled && p.available).length
    const openThreads = state.threads.filter((th) => th.status !== 'settled').length
    const settledThreads = state.threads.length - openThreads
    const channel = s?.updateChannel === 'nightly' ? 'nightly' : 'stable'
    const channelLbl = channel === 'nightly' ? t('settings.maintenance.channel.nightly') : t('settings.maintenance.channel.stable')
    const autoCheck = s ? s.autoCheckUpdates !== false : true
    const telemOn = s ? s.telemetryEnabled !== false : true
    const epVal = telemetryEndpointDraft !== null ? telemetryEndpointDraft : (s?.telemetryEndpoint || '')
    const u = updateInfo || state.availableUpdate
    const curVer = u?.currentVersion || state.appVersion || '0.2.4'
    const curCommit = u?.currentCommit ? ` (${u.currentCommit.slice(0, 7)})` : ''
    const statusBadge = updateBusy
      ? `<span class="badge info">${esc(t('settings.maintenance.update.checking'))}</span>`
      : u?.updateAvailable
        ? `<span class="badge info">${esc(u.latestVersion || u.latestTag ? t('settings.maintenance.update.badge', { version: u.latestVersion || u.latestTag }) : t('settings.maintenance.update.badgeAvailable'))}</span>`
        : u
          ? `<span class="badge ok">${esc(t('settings.maintenance.update.upToDate'))}</span>`
          : `<span class="badge" dir="ltr">v${esc(curVer)}</span>`

    const connLabel = state.connection === 'online'
      ? t('settings.connection.online')
      : state.connection === 'connecting'
        ? t('settings.connection.connecting')
        : t('settings.connection.offline')

    const telemDescHtml = esc(t('settings.maintenance.telemetry.desc', { envVar: '__DNT_ENV__' }))
      .replace('__DNT_ENV__', '<code dir="ltr">DO_NOT_TRACK=1</code>')

    const inventoryCounts = [
      tp('settings.maintenance.diagnostics.counts.projects', state.projects.length),
      t('settings.maintenance.diagnostics.counts.threads', { active: fmtNumber(openThreads), settled: fmtNumber(settledThreads) }),
      t('settings.maintenance.diagnostics.counts.providers', { ready: fmtNumber(ready), total: fmtNumber(state.providers.length) }),
      t('settings.maintenance.diagnostics.counts.ssh', { count: fmtNumber((state.sshHosts || []).length) }),
    ].join(' · ')

    return `
      <h2 class="set-h">${esc(t('settings.maintenance.updates.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.maintenance.updates.desc'))}</p>
      <div class="set-card" data-setting-key="updateChannel">
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">
              <span>${esc(t('settings.maintenance.update.current', { version: curVer, commit: curCommit }))}</span>
              ${statusBadge}
            </div>
            <div class="set-row-sub">${esc(
              u?.updateAvailable
                ? t('settings.maintenance.update.newerReady', { channel: channelLbl })
                : t('settings.maintenance.update.checksSource', { repo: 'hidesname/starcode' })
            )}</div>
          </div>
          <div class="set-row-ctl">
            ${u?.updateAvailable && u?.canSelfUpdate ? `
              <button type="button" class="btn sm btn-light" data-maint="install-update" ${updateInstalling ? 'disabled' : ''}>${icon('download', 'ti-xs')}${esc(updateInstalling ? t('settings.maintenance.update.installing') : t('settings.maintenance.update.install'))}</button>
            ` : ''}
            <button type="button" class="btn sm btn-quiet" data-maint="check-update" ${updateBusy || updateInstalling ? 'disabled' : ''}>${icon('refresh', 'ti-xs')}${esc(updateBusy ? t('settings.maintenance.update.checking') : t('settings.maintenance.update.checkNow'))}</button>
          </div>
        </div>
        ${(u?.note || updateError || u?.releaseNotes || u?.releaseUrl) ? `
          <div class="set-row stack upd-detail-row">
            ${updateError ? `<div class="test-result bad">${icon('alert-triangle', 'ti-xs')}<span>${esc(updateError)}</span></div>` : ''}
            ${!updateError && u?.note ? `<div class="set-row-sub">${esc(u.note)}</div>` : ''}
            ${u?.releaseNotes ? `<pre class="upd-notes" dir="auto">${esc(u.releaseNotes.slice(0, 600))}</pre>` : ''}
            ${u?.releaseUrl ? `<div><a class="cat-key-link" href="${esc(u.releaseUrl)}" target="_blank" rel="noopener noreferrer">${esc(t('settings.maintenance.update.viewOnGithub'))} ${icon('world', 'ti-xs')}</a></div>` : ''}
          </div>` : ''}
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.maintenance.channel.title'))}</div>
            <div class="set-row-sub">${esc(channel === 'nightly' ? t('settings.maintenance.channel.subNightly') : t('settings.maintenance.channel.subStable'))}</div>
          </div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="${esc(t('settings.maintenance.channel.title'))}">
              <button type="button" data-g="updateChannel" data-v="stable" aria-pressed="${channel === 'stable'}">${esc(t('settings.maintenance.channel.stable'))}</button>
              <button type="button" data-g="updateChannel" data-v="nightly" aria-pressed="${channel === 'nightly'}">${esc(t('settings.maintenance.channel.nightly'))}</button>
            </div>
          </div>
        </div>
        <div class="set-row" data-setting-key="autoCheckUpdates">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.maintenance.autoCheck.rowTitle'))}</div>
            <div class="set-row-sub">${esc(t('settings.maintenance.autoCheck.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${autoCheck}" data-g="autoCheckUpdates" aria-label="${esc(t('settings.maintenance.autoCheck.rowTitle'))}"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.maintenance.telemetry.rowHeading'))}</h2>
      <p class="set-desc">${telemDescHtml}</p>
      <div class="set-card" data-setting-key="telemetryEnabled">
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.maintenance.telemetry.title'))}</div>
            <div class="set-row-sub">${esc(t('settings.maintenance.telemetry.sub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${telemOn}" data-g="telemetryEnabled" aria-label="${esc(t('settings.maintenance.telemetry.title'))}"></button>
          </div>
        </div>
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.maintenance.telemetry.inspectTitle'))}</div>
            <div class="set-row-sub">${esc(t('settings.maintenance.telemetry.inspectSub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="btn sm btn-quiet" data-maint="inspect-telemetry">${esc(telemetryPreviewOpen ? t('settings.maintenance.telemetry.hidePayload') : t('settings.maintenance.telemetry.inspectPayload'))}</button>
          </div>
        </div>
        ${telemetryPreviewOpen && telemetryPreview ? `
          <div class="set-row stack">
            <div class="telem-preview-box">
              <div class="telem-meta-row">
                <span class="badge ${telemetryPreview.enabled ? 'ok' : ''}">${esc(telemetryPreview.doNotTrack ? t('settings.maintenance.telemetry.disabledDnt') : telemetryPreview.enabled ? t('settings.maintenance.telemetry.enabled') : t('settings.maintenance.telemetry.optedOut'))}</span>
                <span class="secondary">${esc(telemetryPreview.endpointConfigured ? t('settings.maintenance.telemetry.endpointConfigured') : t('settings.maintenance.telemetry.endpointNone'))}</span>
              </div>
              <pre class="telem-json" dir="ltr">${esc(JSON.stringify(telemetryPreview.payload, null, 2))}</pre>
              <ul class="telem-fields">
                ${(telemetryPreview.fieldsExplanation || []).map((f) => `<li>${esc(f)}</li>`).join('')}
              </ul>
            </div>
          </div>` : ''}
        <div class="set-row stack">
          <div class="set-row-title">${esc(t('settings.maintenance.telemetry.endpointTitle'))} <span class="secondary" style="font-weight:400;font-size:12px">${esc(t('common.optional'))}</span></div>
          <div class="telem-ep-row">
            <input type="url" class="input mono" dir="ltr" data-telem-ep value="${esc(epVal)}" placeholder="${esc(t('settings.maintenance.telemetry.endpointPlaceholder'))}" spellcheck="false" />
            <button type="button" class="btn sm btn-quiet" data-maint="save-telem-ep">${esc(t('common.save'))}</button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.maintenance.backup.heading'))}</h2>
      <p class="set-desc">${esc(t('settings.maintenance.backup.desc'))}</p>
      <div class="set-card" data-setting-key="exportSettings">
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.maintenance.backup.exportTitle'))}</div>
            <div class="set-row-sub">${esc(t('settings.maintenance.backup.exportSub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="btn sm btn-quiet" data-maint="export">${icon('download')}${esc(t('settings.maintenance.backup.exportBtn'))}</button>
          </div>
        </div>
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.maintenance.backup.importTitle'))}</div>
            <div class="set-row-sub">${esc(t('settings.maintenance.backup.importSub'))}</div>
          </div>
          <div class="set-row-ctl">
            <input type="file" class="sr-only" id="settings-import-file" data-maint-import accept="application/json,.json" />
            <label for="settings-import-file" class="btn sm btn-quiet">${icon('file-plus')}${esc(t('settings.maintenance.backup.importBtn'))}</label>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.maintenance.state.heading'))}</h2>
      <div class="set-card" data-setting-key="resetAll">
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.maintenance.state.resetUiTitle'))}</div>
            <div class="set-row-sub">${esc(t('settings.maintenance.state.resetUiSub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="btn sm btn-quiet" data-maint="reset-ui">${esc(t('settings.maintenance.state.resetUiBtn'))}</button>
          </div>
        </div>
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">${esc(t('settings.maintenance.state.resetAllTitle'))}</div>
            <div class="set-row-sub">${esc(t('settings.maintenance.state.resetAllSub'))}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="btn sm btn-danger" data-maint="reset-all">${icon('refresh')}${esc(t('settings.maintenance.state.resetAllBtn'))}</button>
          </div>
        </div>
      </div>

      <h2 class="set-h">${esc(t('settings.maintenance.diagnostics.heading'))}</h2>
      <div class="set-card">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">${esc(t('settings.maintenance.diagnostics.daemon'))}</div><div class="set-row-sub">${esc(t('settings.maintenance.diagnostics.daemonSub'))}</div></div>
          <div class="set-row-ctl">
            <span class="badge ${state.connection === 'online' ? 'ok' : 'warn'}">${esc(connLabel)}</span>
            <button type="button" class="btn sm btn-ghost" data-maint="reload">${icon('refresh')}${esc(t('settings.maintenance.diagnostics.sync'))}</button>
          </div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">${esc(t('settings.maintenance.diagnostics.inventory'))}</div><div class="set-row-sub">${esc(t('settings.maintenance.diagnostics.inventorySub', { dir: '.star-data' }))}</div></div>
          <div class="set-row-ctl">
            <span class="secondary num" style="font-size:12.5px">${esc(inventoryCounts)}</span>
          </div>
        </div>
      </div>`
  }

  // ═════════ 12. About ═════════
  function aboutHtml() {
    const h = state.host
    const ready = state.providers.filter((p) => p.enabled && p.available).length
    const connLabel = state.connection === 'online'
      ? t('settings.connection.online')
      : state.connection === 'connecting'
        ? t('settings.connection.connecting')
        : t('settings.connection.offline')
    const aboutVer = state.appVersion || state.availableUpdate?.currentVersion || '0.2.4'
    return `<div class="about-hero" data-setting-key="aboutInfo">
        <img src="/assets/starsides.svg" alt="" />
        <span class="name">${esc(t('app.title'))}</span>
        <button type="button" class="about-ver-pill mono" data-about-ver>v${esc(aboutVer)}</button>
        <span class="tag">${esc(t('settings.about.tagline'))}</span>
      </div>
      <div class="set-card">
        <div class="set-row"><div class="grow"><div class="set-row-title">${esc(t('settings.about.host'))}</div></div><span class="secondary" dir="ltr" style="font-size:13px">${esc(h?.hostname || t('common.unknown'))}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">${esc(t('settings.about.os'))}</div></div><span class="secondary" dir="ltr" style="font-size:13px">${esc(h?.os || t('common.unknown'))}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">${esc(t('settings.about.fileManager'))}</div></div><span class="secondary" style="font-size:13px">${esc(fileManagerName())}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">${esc(t('settings.about.daemon'))}</div></div><span class="badge ${state.connection === 'online' ? 'ok' : 'warn'}">${esc(connLabel)}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">${esc(t('settings.about.providersReady'))}</div></div><span class="secondary num" style="font-size:13px">${esc(t('settings.about.readyOf', { ready: fmtNumber(ready), total: fmtNumber(state.providers.length) }))}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">${esc(t('settings.about.counts'))}</div></div><span class="secondary num" style="font-size:13px">${esc(fmtNumber(state.projects.length))} · ${esc(fmtNumber(state.threads.length))} · ${esc(fmtNumber((state.sshHosts || []).length))}</span></div>
      </div>`
  }

  // ═════════ Multi-select Navigation Entries Popover ═════════
  function openNavEntriesPopover(anchor) {
    if (!state.settings) return
    const current = new Set(
      Array.isArray(state.settings.sidebarNavItems) ? state.settings.sidebarNavItems : ALL_SIDEBAR_NAV_IDS,
    )
    const box = el(`<div class="nav-picker">
      <div class="nav-picker-head">${esc(t('settings.general.sidebarNav.popoverTitle'))}</div>
      <div class="nav-picker-list"></div>
      <div class="nav-picker-foot">
        <button type="button" class="btn sm btn-ghost" data-np-all>${esc(t('settings.general.sidebarNav.showAll'))}</button>
        <button type="button" class="btn sm btn-ghost" data-np-none>${esc(t('settings.general.sidebarNav.hideAll'))}</button>
      </div>
    </div>`)
    const listEl = box.querySelector('.nav-picker-list')

    function paintList() {
      listEl.innerHTML = HUB_ITEMS.map((item) => {
        const onItem = current.has(item.id)
        return `<button type="button" class="nav-picker-item" data-np-id="${esc(item.id)}" role="menuitemcheckbox" aria-checked="${onItem}">
          <span class="nav-picker-ic">${HUB_ICONS[item.id]}</span>
          <span class="grow truncate">${esc(item.label)}</span>
          <span class="nav-picker-check${onItem ? ' on' : ''}">${icon('check', 'ti-xs')}</span>
        </button>`
      }).join('')
    }

    function commit() {
      const ordered = HUB_ITEMS.map((i) => i.id).filter((id) => current.has(id))
      saveSettings({ sidebarNavItems: ordered })
      const lbl = anchor.querySelector('.label')
      if (lbl) lbl.textContent = t('settings.general.sidebarNav.countOn', { on: fmtNumber(ordered.length), total: fmtNumber(HUB_ITEMS.length) })
    }

    box.addEventListener('click', (e) => {
      const row = e.target.closest('[data-np-id]')
      if (row) {
        const id = row.dataset.npId
        if (current.has(id)) current.delete(id)
        else current.add(id)
        paintList()
        commit()
        return
      }
      if (e.target.closest('[data-np-all]')) {
        HUB_ITEMS.forEach((i) => current.add(i.id))
        paintList()
        commit()
      } else if (e.target.closest('[data-np-none]')) {
        current.clear()
        paintList()
        commit()
      }
    })

    paintList()
    openPopover(anchor, box, { placement: 'bottom', align: 'end', className: 'popover-nav-picker' })
  }

  // ═════════ Export / Import Maintenance ═════════
  function exportSettingsJson() {
    if (!state.settings) return
    const payload = {
      schema: 'star-code-settings-v1',
      exportedAt: new Date().toISOString(),
      settings: { ...state.settings, customBackgroundVersion: null },
      sidebarGlass: getSidebarGlass(),
    }
    const blob = new Blob([JSON.stringify(payload, null, 2)], { type: 'application/json' })
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = `star-code-settings-${new Date().toISOString().slice(0, 10)}.json`
    document.body.appendChild(a)
    a.click()
    a.remove()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
    toast(t('settings.maintenance.toast.exported'), 'ok')
  }

  async function importSettingsFile(file) {
    if (!file || !state.settings) return
    try {
      const text = await file.text()
      const parsed = JSON.parse(text)
      const incoming = parsed?.settings && typeof parsed.settings === 'object' ? parsed.settings : parsed
      if (!incoming || typeof incoming !== 'object') throw new Error(t('settings.maintenance.importInvalid'))
      const allowed = {}
      for (const k of Object.keys(state.settings)) {
        if (k === 'customBackgroundVersion') continue
        if (Object.hasOwn(incoming, k) && incoming[k] !== undefined) allowed[k] = incoming[k]
      }
      if (parsed?.sidebarGlass && typeof parsed.sidebarGlass === 'object') {
        setSidebarGlass(parsed.sidebarGlass)
      }
      await saveSettings(allowed)
      if (typeof allowed.confirmDeleteThread === 'boolean') setConfirmDeleteThread(allowed.confirmDeleteThread)
      toast(t('settings.maintenance.toast.imported'), 'ok')
      renderBody()
    } catch (err) {
      toast(t('settings.maintenance.toast.importFailed', { error: bidi(err.message) }), 'error')
    }
  }

  // ═════════ Events ═════════
  function onBodyInput(e) {
    if (e.target.matches('[data-glass-tint]')) {
      const v = Number(e.target.value)
      const valEl = body.querySelector('[data-glass-tint-val]')
      if (valEl) valEl.textContent = fmtPercent(v / 100)
      setSidebarGlass({ tint: v })
      return
    }
    if (e.target.matches('[data-bg-opacity]') && state.settings) {
      const v = Number(e.target.value)
      state.settings.backgroundOpacity = v
      const valEl = body.querySelector('[data-bg-opacity-val]')
      if (valEl) valEl.textContent = fmtPercent(v / 100)
      applyAppearance(state.settings)
      return
    }
    if (e.target.matches('[data-chat-font]') && state.settings) {
      const v = Number(e.target.value)
      state.settings.chatFontSize = v
      const valEl = body.querySelector('[data-chat-font-val]')
      if (valEl) valEl.textContent = `${v}px`
      document.documentElement.style.setProperty('--chat-font-size', `${v}px`)
      return
    }
    if (e.target.matches('[data-term-font]') && state.settings) {
      const v = Number(e.target.value)
      state.settings.terminalFontSize = v
      const valEl = body.querySelector('[data-term-font-val]')
      if (valEl) valEl.textContent = `${v}px`
      return
    }
    if (e.target.matches('[data-custom-instr]')) {
      customInstructionsDraft = e.target.value
      customInstructionsDirty = customInstructionsDraft !== (state.settings?.customInstructions || '')
      const cnt = body.querySelector('[data-instr-count]')
      if (cnt) {
        cnt.textContent = tp('settings.agents.instructions.chars', customInstructionsDraft.trim().length)
          + (customInstructionsDirty ? ` · ${t('settings.agents.instructions.unsaved')}` : '')
      }
      const saveBtn = body.querySelector('[data-g="saveInstructions"]')
      if (saveBtn) saveBtn.disabled = !customInstructionsDirty
      return
    }
    if (e.target.matches('[data-telem-ep]')) {
      telemetryEndpointDraft = e.target.value
      return
    }
    const f = e.target.dataset.f
    if (f && editor) {
      editor[f] = e.target.value
      if (f === 'modelsText' && editor.fetched) {
        const ids = new Set(editor.modelsText.split(/[,\n]/).map((s) => s.trim()).filter(Boolean))
        editor.selected = new Set(editor.fetched.filter((m) => ids.has(m.id)).map((m) => m.id))
        body.querySelectorAll('[data-model]').forEach((b) => b.setAttribute('aria-pressed', String(editor.selected.has(b.dataset.model))))
      }
    }
  }

  function onBodyChange(e) {
    if (e.target.matches('[data-bg-opacity]')) {
      saveSettings({ backgroundOpacity: Number(e.target.value) })
      return
    }
    if (e.target.matches('[data-chat-font]')) {
      saveSettings({ chatFontSize: Number(e.target.value) })
      return
    }
    if (e.target.matches('[data-term-font]')) {
      saveSettings({ terminalFontSize: Number(e.target.value) })
      return
    }
    if (e.target.matches('[data-bg-file]')) {
      const file = e.target.files?.[0]
      e.target.value = ''
      if (file) handleBackgroundUpload(file)
      return
    }
    if (e.target.matches('[data-maint-import]')) {
      const file = e.target.files?.[0]
      e.target.value = ''
      if (file) importSettingsFile(file)
    }
  }

  function onBodyDragOver(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (!zone) return
    e.preventDefault()
    zone.classList.add('dragover')
  }

  function onBodyDragLeave(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (zone && !zone.contains(e.relatedTarget)) zone.classList.remove('dragover')
  }

  function onBodyDrop(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (!zone) return
    e.preventDefault()
    zone.classList.remove('dragover')
    const file = e.dataTransfer?.files?.[0]
    if (file) handleBackgroundUpload(file)
  }

  function onBodyClick(e) {
    if (handleEmailBlurClick(e)) return

    const jumpTab = e.target.closest('[data-jump-tab]')
    if (jumpTab) {
      go(jumpTab.dataset.jumpTab)
      return
    }

    const jumpBtn = e.target.closest('[data-search-jump]')
    if (jumpBtn) {
      const targetTab = jumpBtn.dataset.searchJump
      pendingHighlightKey = jumpBtn.dataset.jumpKey || null
      navFilter = ''
      if (searchInput) searchInput.value = ''
      go(targetTab)
      return
    }

    const glassMode = e.target.closest('[data-glass-mode]')
    if (glassMode) {
      setSidebarGlass({ mode: glassMode.dataset.glassMode })
      renderBody()
      return
    }
    const glassTone = e.target.closest('[data-glass-tone]')
    if (glassTone) {
      setSidebarGlass({ tone: glassTone.dataset.glassTone })
      renderBody()
      return
    }
    const bgPreset = e.target.closest('[data-bg-preset]')
    if (bgPreset && state.settings) {
      saveSettings({ backgroundPreset: bgPreset.dataset.bgPreset })
      return
    }
    const bgPlace = e.target.closest('[data-bg-place]')
    if (bgPlace && state.settings) {
      saveSettings({ backgroundPlacement: bgPlace.dataset.bgPlace })
      return
    }
    const bgRemove = e.target.closest('[data-bg-remove]')
    if (bgRemove) {
      api.deleteBackground().then((saved) => {
        if (saved) { state.settings = saved; applyAppearance(saved) }
        renderBody()
        toast(t('settings.appearance.upload.removed'), 'ok')
      }).catch((err) => toast(t('settings.appearance.upload.removeFailed', { error: bidi(err.message) }), 'error'))
      return
    }

    const projBtn = e.target.closest('[data-proj]')
    if (projBtn) {
      const act = projBtn.dataset.proj
      const pid = projBtn.closest('[data-proj-id]')?.dataset.projId
      const proj = state.projects.find((x) => x.id === pid)
      if (act === 'add') openAddProject()
      else if (act === 'edit' && proj) openEditProject(proj)
      else if (act === 'explorer' && proj) openExplorer(proj.path)
      else if (act === 'delete' && proj) {
        const needsConfirm = state.settings?.confirmDeleteProject !== false
        if (needsConfirm && !armed(projBtn)) return
        deleteProject(proj.id)
      }
      return
    }

    if (e.target.closest('[data-about-ver]')) {
      aboutVerClicks += 1
      clearTimeout(aboutVerTimer)
      if (aboutVerClicks >= 5) {
        aboutVerClicks = 0
        setUI({ settings: false })
        openOwnerPortal()
      } else {
        aboutVerTimer = setTimeout(() => { aboutVerClicks = 0 }, 2500)
      }
      return
    }

    const maintBtn = e.target.closest('[data-maint]')
    if (maintBtn) {
      const act = maintBtn.dataset.maint
      if (act === 'check-update') checkUpdatesNow()
      else if (act === 'install-update') installUpdateNow()
      else if (act === 'inspect-telemetry') toggleTelemetryPreview()
      else if (act === 'save-telem-ep') {
        const val = (telemetryEndpointDraft !== null ? telemetryEndpointDraft : (state.settings?.telemetryEndpoint || '')).trim()
        if (val && !/^https?:\/\//i.test(val)) {
          toast(t('settings.maintenance.telemetry.endpointInvalid'), 'error')
          return
        }
        saveSettings({ telemetryEndpoint: val }).then(() => {
          telemetryEndpointDraft = null
          toast(t('settings.maintenance.telemetry.endpointSaved'), 'ok')
          if (telemetryPreviewOpen) api.telemetryPreview().then((p) => { telemetryPreview = p; renderBody() }).catch(() => {})
        })
      }
      else if (act === 'export') exportSettingsJson()
      else if (act === 'reset-ui') {
        saveJSON('sc.collapsed', {})
        try { localStorage.removeItem('sc.termHeight') } catch { /* ignore */ }
        setSidebarGlass({ mode: 'acrylic', tone: 'black', tint: 80 })
        setUI({ collapsed: {} })
        toast(t('settings.maintenance.toast.layoutReset'), 'ok')
      } else if (act === 'reset-all') {
        if (!armed(maintBtn, `${icon('refresh')}${esc(t('settings.maintenance.state.confirmRestore'))}`)) return
        const merged = {}
        for (const fn of Object.values(TAB_DEFAULTS)) Object.assign(merged, fn())
        setSidebarGlass({ mode: 'acrylic', tone: 'black', tint: 80 })
        setConfirmDeleteThread(true)
        customInstructionsDraft = ''
        customInstructionsDirty = false
        saveSettings(merged).then(() => {
          toast(t('settings.maintenance.toast.allRestored'), 'ok')
          renderBody()
        })
      } else if (act === 'reload') {
        api.bootstrap().then((snap) => {
          if (snap?.settings) { state.settings = snap.settings; applyAppearance(snap.settings) }
          toast(t('settings.maintenance.toast.synced'), 'ok')
          renderBody()
        }).catch((err) => toast(t('settings.maintenance.toast.syncFailed', { error: bidi(err.message) }), 'error'))
      }
      return
    }

    const acctBtn = e.target.closest('[data-acct]')
    if (acctBtn) {
      const act = acctBtn.dataset.acct
      const aid = acctBtn.dataset.aid
      const pid = acctBtn.closest('[data-pid]')?.dataset.pid
      const p = pid ? providerById(pid) : null
      if (p) handleAccountAction(p, act, aid, acctBtn)
      return
    }

    const pBtn = e.target.closest('[data-p]')
    const gBtn = e.target.closest('[data-g]')
    const modelPill = e.target.closest('[data-model]')

    if (modelPill && editor) {
      const id = modelPill.dataset.model
      if (editor.selected.has(id)) editor.selected.delete(id)
      else editor.selected.add(id)
      const typed = editor.modelsText.split(/[,\n]/).map((s) => s.trim()).filter((s) => s && !(editor.fetched || []).some((m) => m.id === s))
      editor.modelsText = [...typed, ...editor.fetched.filter((m) => editor.selected.has(m.id)).map((m) => m.id)].join(', ')
      renderBody()
      return
    }

    if (pBtn) {
      const act = pBtn.dataset.p
      const pid = pBtn.closest('[data-pid]')?.dataset.pid
      const p = pid ? providerById(pid) : null
      if (act === 'catalog') { openProviderCatalog() }
      else if (act === 'new') { editor = editorFrom(null); renderBody(); body.querySelector('#pf-name')?.focus() }
      else if (act === 'acct-toggle' && p) {
        if (expandedAccounts.has(p.id)) expandedAccounts.delete(p.id)
        else expandedAccounts.add(p.id)
        renderBody()
      }
      else if (act === 'edit' && p) { editor = editor && editor.id === p.id ? null : editorFrom(p); renderBody() }
      else if (act === 'toggle' && p) toggleProvider(p, pBtn)
      else if (act === 'cancel') { editor = null; renderBody() }
      else if (act === 'save') saveEditor()
      else if (act === 'test') testEditor()
      else if (act === 'connect' && p) { openAuthFlowModal(p, { mode: 'connect' }) }
      else if (act === 'reconnect' && p) { openAuthFlowModal(p, { mode: 'reconnect' }) }
      else if (act === 'login' && p) { openAuthFlowModal(p, { mode: 'connect' }) }
      else if (act === 'login-cancel' && p) cancelLogin(p)
      else if (act === 'logout' && p) logoutProv(p)
      else if (act === 'auth-check' && p) refreshAuth(p)
      else if (act === 'delete' && editor?.id) {
        if (!armed(pBtn, `${icon('trash')}${esc(t('settings.providers.confirmDelete'))}`)) return
        const id = editor.id
        api.deleteProvider(id).then(() => {
          state.providers = state.providers.filter((x) => x.id !== id)
          editor = null
          renderBody()
          toast(t('settings.providers.toast.deleted'), 'ok')
        }).catch((err) => toast(t('settings.providers.toast.deleteFailed', { error: bidi(err.message) }), 'error'))
      } else if (act === 'kind' && editor) {
        openDropdown(pBtn, PROVIDER_KINDS.map((k) => ({ value: k.value, label: k.label, sub: k.sub })), editor.kind, (v) => {
          const prevKind = kindInfo(editor.kind)
          const next = kindInfo(v)
          editor.kind = v
          if (!editor.baseUrl || editor.baseUrl === prevKind.url) editor.baseUrl = next.url || ''
          if (!editor.name || editor.name === prevKind.label) editor.name = ''
          editor.test = null
          renderBody()
        })
      }
      return
    }

    if (gBtn && state.settings) {
      const g = gBtn.dataset.g
      const s = state.settings

      if (g === 'locale') {
        openDropdown(gBtn, localeOptions(), s.locale || 'en', async (v) => {
          const prev = state.settings?.locale || 'en'
          await saveSettings({ locale: v })
          if ((state.settings?.locale || 'en') === v) {
            await setLocale(v)
            if (v !== prev) {
              toast(t('settings.general.language.changed', { name: getLocaleInfo().nativeName }), 'ok', 2800)
            }
          }
        })
      } else if (g === 'sidebarNavItems') {
        if (gBtn.getAttribute('aria-expanded') === 'true') { closePopover(); return }
        openNavEntriesPopover(gBtn)
      } else if (g === 'projectOrder') {
        openDropdown(gBtn, PROJECT_ORDER_OPTIONS.map((o) => ({ value: o.value, label: o.label, sub: o.sub })), s.projectOrder || 'recent', (v) => saveSettings({ projectOrder: v }))
      } else if (g === 'terminalDefaultShell') {
        const items = [
          { value: '', label: t('settings.terminal.defaultShell.auto'), sub: t('settings.terminal.defaultShell.autoSub') },
          ...availableShells.map((sh) => ({ value: sh.id, label: shellDisplayLabel(sh), sub: sh.id })),
        ]
        openDropdown(gBtn, items, s.terminalDefaultShell || '', (v) => saveSettings({ terminalDefaultShell: v }))
      } else if (g === 'terminalScrollback') {
        openDropdown(gBtn, SCROLLBACK_OPTIONS.map((o) => ({ value: o.value, label: o.label })), String(s.terminalScrollback || 5000), (v) => saveSettings({ terminalScrollback: Number(v) }))
      } else if (g === 'terminalCursorStyle') {
        saveSettings({ terminalCursorStyle: gBtn.dataset.v })
      } else if (g === 'sshDefaultTimeoutSecs') {
        openDropdown(gBtn, SSH_TIMEOUT_OPTIONS.map((o) => ({ value: o.value, label: o.label })), String(s.sshDefaultTimeoutSecs || 60), (v) => saveSettings({ sshDefaultTimeoutSecs: Number(v) }))
      } else if (g === 'openSshHub') {
        setUI({ settings: false })
        openHub('ssh')
      } else if (g === 'density') {
        saveSettings({ compactDensity: gBtn.dataset.v === 'compact' })
      } else if (g === 'sendKey') {
        saveSettings({ sendKey: gBtn.dataset.v })
      } else if (g === 'updateChannel') {
        const nextCh = gBtn.dataset.v === 'nightly' ? 'nightly' : 'stable'
        saveSettings({ updateChannel: nextCh }).then(() => {
          if (telemetryPreviewOpen) api.telemetryPreview().then((p) => { telemetryPreview = p; renderBody() }).catch(() => {})
          checkUpdatesNow(nextCh)
        })
      } else if (g === 'provider') {
        const items = state.providers.map((p) => ({ value: p.id, label: p.name, sub: `${kindInfo(p.kind).label} · ${providerStatus(p).label}`, disabled: !p.enabled }))
        openDropdown(gBtn, items, s.defaultProviderId, (v) => {
          const p = providerById(v)
          const model = p?.models.find((m) => m.id === s.defaultModelId) || p?.models[0]
          saveSettings({ defaultProviderId: v, defaultModelId: model ? model.id : s.defaultModelId })
        }, { empty: t('settings.agents.provider.empty') })
      } else if (g === 'model') {
        const p = providerById(s.defaultProviderId)
        const items = (p?.models || []).map((m) => ({ value: m.id, label: m.label || m.id, sub: m.id }))
        openDropdown(gBtn, items, s.defaultModelId, (v) => saveSettings({ defaultModelId: v }), { empty: t('settings.agents.model.empty') })
      } else if (g === 'effort') {
        saveSettings({ defaultEffort: gBtn.dataset.v })
      } else if (g === 'perm') {
        saveSettings({ defaultPermissionMode: gBtn.dataset.v })
      } else if (g === 'saveInstructions') {
        const val = customInstructionsDraft !== null ? customInstructionsDraft : (s.customInstructions || '')
        customInstructionsDirty = false
        saveSettings({ customInstructions: val }).then(() => {
          toast(t('settings.agents.instructions.saved'), 'ok')
          renderBody()
        })
      } else if (g === 'clearInstructions') {
        customInstructionsDraft = ''
        customInstructionsDirty = false
        saveSettings({ customInstructions: '' }).then(() => {
          toast(t('settings.agents.instructions.cleared'), 'ok')
          renderBody()
        })
      } else if (g === 'desktopNotifications') {
        const next = !s.desktopNotifications
        if (next && typeof Notification !== 'undefined' && Notification.permission === 'default') {
          Notification.requestPermission().then((perm) => {
            if (perm === 'granted') {
              saveSettings({ desktopNotifications: true })
            } else {
              toast(t('settings.general.desktopNotifications.denied'), 'info')
              renderBody()
            }
          }).catch(() => saveSettings({ desktopNotifications: false }))
        } else {
          gBtn.setAttribute('aria-checked', String(next))
          saveSettings({ desktopNotifications: next })
        }
      } else if (g === 'confirmDeleteThread') {
        const next = s.confirmDeleteThread === false
        gBtn.setAttribute('aria-checked', String(next))
        setConfirmDeleteThread(next)
        saveSettings({ confirmDeleteThread: next })
      } else {
        // Generic boolean toggle keys in AppSettings
        const boolDefaults = {
          inAppNotifications: true,
          workingSection: true,
          showSettledSection: true,
          showHostTelemetry: true,
          confirmSettleThread: false,
          confirmDeleteProject: true,
          confirmCloseTerminal: false,
          reducedMotion: false,
          blurEmails: true,
          showContextRing: true,
          expandWorkByDefault: false,
          showMessageMeta: true,
          showTimestamps: true,
          autoCheckpoints: true,
          defaultWorktree: false,
          autoOpenDiffOnFinish: false,
          diffWrapLines: false,
          terminalCursorBlink: true,
          enableSshTools: true,
          autoCheckUpdates: true,
          telemetryEnabled: true,
        }
        if (Object.hasOwn(boolDefaults, g)) {
          const cur = s[g] === undefined ? boolDefaults[g] : !!s[g]
          const next = !cur
          gBtn.setAttribute('aria-checked', String(next))
          saveSettings({ [g]: next }).then(() => {
            if (g === 'telemetryEnabled' && telemetryPreviewOpen) {
              api.telemetryPreview().then((p) => { telemetryPreview = p; renderBody() }).catch(() => {})
            }
          })
        }
      }
    }
  }

  function findExistingCatalogProviders(item) {
    const normUrl = (u) => String(u || '').trim().replace(/\/+$/, '').toLowerCase()
    const itemUrl = normUrl(item.baseUrl)
    const itemName = item.name.toLowerCase()
    return state.providers.filter((p) => {
      if (!isHttp(item.kind)) return p.kind === item.kind
      if (itemUrl && normUrl(p.baseUrl) === itemUrl) return true
      const pname = (p.name || '').toLowerCase()
      return (pname === itemName || pname.startsWith(`${itemName} `)) && p.kind === item.kind
    })
  }

  function nextProviderInstanceName(baseName) {
    const clean = String(baseName || 'Provider').replace(/\s+\d+$/, '').trim()
    const taken = new Set(state.providers.map((p) => (p.name || '').trim().toLowerCase()))
    if (!taken.has(clean.toLowerCase())) return clean
    let n = 2
    while (taken.has(`${clean} ${n}`.toLowerCase())) n += 1
    return `${clean} ${n}`
  }

  function editorFromCatalog(item, existing = null, typedApiKey = '', typedBaseUrl = '') {
    const http = isHttp(item.kind)
    const models = (existing?.models?.length ? existing.models : item.models || []).slice()
    return {
      id: existing?.id || null,
      kind: item.kind,
      name: existing?.name || item.name,
      baseUrl: http ? (typedBaseUrl || existing?.baseUrl || item.baseUrl || '') : '',
      apiKey: typedApiKey || '',
      command: !http ? (existing?.command || item.command || '') : '',
      args: !http ? (existing?.args || []).join(' ') : '',
      models,
      modelsText: models.map((m) => m.id).join(', '),
      fetched: null,
      selected: new Set(),
      test: null,
      busy: false,
      hasApiKey: !!existing?.hasApiKey,
      enabled: true,
    }
  }

  function openProviderCatalog() {
    let query = ''
    let category = 'all'
    let picked = null
    let instanceMode = 'new' // 'new' | 'update'
    let draftKey = ''
    let draftUrl = ''
    let draftName = ''
    let busy = false
    let status = null
    let catModal = null

    const box = el(`<div class="modal modal-catalog"></div>`)

    function matches(item, tokens) {
      if (category !== 'all' && item.category !== category) return false
      if (!tokens.length) return true
      const hay = foldSearch([
        item.name, item.subtitle, item.badge, item.aliases, item.slug, item.baseUrl, item.kind,
        ...(item.models || []).flatMap((m) => [m.id, m.label]),
      ].filter(Boolean).join(' '))
      return tokens.every((tok) => hay.includes(tok))
    }

    function selectProvider(item) {
      const existingList = findExistingCatalogProviders(item)
      const existing = existingList[0] || null
      picked = item
      instanceMode = 'new'
      draftKey = ''
      draftUrl = existing?.baseUrl || item.baseUrl || ''
      draftName = existingList.length ? nextProviderInstanceName(item.name) : item.name
      busy = false
      status = null
      renderCatalog()
      requestAnimationFrame(() => {
        const inp = box.querySelector('[data-cat-key], [data-cat-name], [data-cat-url], [data-cat-connect]')
        inp?.focus({ preventScroll: true })
      })
    }

    async function addAndOpenAuthFlow(item) {
      if (!item || busy) return
      const existingList = findExistingCatalogProviders(item)
      const targetExisting = instanceMode === 'update' ? (existingList[0] || null) : null
      const http = isHttp(item.kind)
      busy = true
      status = null
      renderCatalog()
      try {
        const saved = targetExisting || await api.upsertProvider({
          id: null,
          name: draftName.trim() || nextProviderInstanceName(item.name),
          kind: item.kind,
          enabled: true,
          baseUrl: http ? (draftUrl.trim() || item.baseUrl) : null,
          apiKey: null,
          command: !http ? (item.command || null) : null,
          args: !http ? (item.args || []) : [],
          models: item.models || [],
        })
        if (saved) {
          const i = state.providers.findIndex((p) => p.id === saved.id)
          if (i >= 0) state.providers[i] = saved
          else state.providers.push(saved)
        }
        busy = false
        catModal?.close()
        renderBody()
        if (saved) {
          openAuthFlowModal(saved, { mode: 'connect' })
        }
      } catch (err) {
        busy = false
        status = { ok: false, detail: err.message || t('settings.providers.catalog.addFailed') }
        renderCatalog()
      }
    }

    async function connectPicked({ testAfter = true } = {}) {
      if (!picked || busy) return
      const item = picked
      const existingList = findExistingCatalogProviders(item)
      const existing = instanceMode === 'update' ? (existingList[0] || null) : null
      const http = isHttp(item.kind)
      const needsKey = http && !item.local
      if (needsKey && !draftKey.trim() && !existing?.hasApiKey) {
        status = { ok: false, detail: t('settings.providers.catalog.keyRequired', { provider: item.name }) }
        renderCatalog()
        box.querySelector('[data-cat-key]')?.focus()
        return
      }
      busy = true
      status = null
      renderCatalog()
      try {
        const saved = await api.upsertProvider({
          id: existing?.id || null,
          name: draftName.trim() || (existing ? existing.name : nextProviderInstanceName(item.name)),
          kind: item.kind,
          enabled: true,
          baseUrl: http ? (draftUrl.trim() || item.baseUrl) : null,
          apiKey: http && draftKey.trim() ? draftKey.trim() : null,
          command: !http ? (existing?.command || item.command || null) : null,
          args: !http ? (existing?.args || item.args || []) : [],
          models: existing?.models?.length ? existing.models : (item.models || []),
        })
        if (saved) {
          const i = state.providers.findIndex((p) => p.id === saved.id)
          if (i >= 0) state.providers[i] = saved
          else state.providers.push(saved)
        }
        if (testAfter && http && saved) {
          const res = await api.testProvider(saved.id)
          if (!res?.ok) {
            busy = false
            status = { ok: false, detail: res?.detail || t('settings.providers.catalog.testFailed') }
            renderCatalog()
            return
          }
          if (res.models && res.models.length && (!saved.models.length || item.local)) {
            const updated = await api.upsertProvider({
              id: saved.id,
              name: saved.name,
              kind: saved.kind,
              enabled: true,
              baseUrl: saved.baseUrl,
              apiKey: null,
              command: null,
              args: [],
              models: res.models,
            })
            if (updated) {
              const i = state.providers.findIndex((p) => p.id === updated.id)
              if (i >= 0) state.providers[i] = updated
            }
          }
          const count = res.models?.length || saved.models.length
          toast(
            count
              ? tp('settings.providers.catalog.connectedModels', count, { name: bidi(saved.name) })
              : t('settings.providers.catalog.connected', { name: bidi(saved.name) }),
            'ok',
          )
        } else if (saved) {
          toast(t('settings.providers.catalog.added', { name: bidi(saved.name) }), 'ok')
        }
        busy = false
        catModal?.close()
        renderBody()
        if (!http && saved && saved.authMethods?.length) {
          openAuthFlowModal(saved, { mode: 'connect' })
        }
      } catch (err) {
        busy = false
        status = { ok: false, detail: err.message || t('settings.providers.catalog.connectFailed') }
        renderCatalog()
      }
    }

    function renderGrid(gridEl) {
      const tokens = foldSearch(query.trim()).split(/\s+/).filter(Boolean)
      const list = OFFICIAL_PROVIDERS.filter((item) => matches(item, tokens))
      if (!list.length) {
        gridEl.innerHTML = `<div class="cat-empty">
          <span>${esc(t('settings.providers.catalog.noResults', { query: bidi(query.trim()) }))}</span>
          <div class="cat-empty-actions">
            <button type="button" class="btn sm btn-ghost" data-cat-reset>${esc(t('settings.providers.catalog.clearSearch'))}</button>
            <button type="button" class="btn sm btn-light" data-cat-custom>${icon('plus')}${esc(t('settings.providers.addCustom'))}</button>
          </div>
        </div>`
        return
      }
      gridEl.innerHTML = list.map((item) => {
        const existingList = findExistingCatalogProviders(item)
        const count = existingList.length
        return `<button type="button" class="cat-card${count ? ' is-added' : ''}" data-cat-pick="${esc(item.slug)}">
          <span class="cat-logo"><img class="brand-logo brand-logo-lg" src="/assets/models/${esc(item.logo)}.svg" alt="" loading="lazy" decoding="async" /></span>
          <span class="cat-info">
            <span class="cat-name-row">
              <span class="cat-name truncate">${esc(item.name)}</span>
              ${count ? `<span class="badge ok">${esc(tp('settings.providers.catalog.addedCount', count))}</span>` : `<span class="cat-tag">${esc(item.badge)}</span>`}
            </span>
            <span class="cat-sub truncate">${esc(item.subtitle)}</span>
          </span>
          ${icon('chevron-right', 'cat-chev')}
        </button>`
      }).join('')
    }

    function renderCatalog() {
      if (!picked) {
        const counts = { all: OFFICIAL_PROVIDERS.length }
        for (const item of OFFICIAL_PROVIDERS) counts[item.category] = (counts[item.category] || 0) + 1

        box.innerHTML = `
          <div class="modal-head cat-head">
            <div>
              <h2 class="modal-title">${esc(t('settings.providers.catalog.title'))}</h2>
              <p class="cat-head-sub">${esc(t('settings.providers.catalog.sub'))}</p>
            </div>
            <button type="button" class="close-orb" data-cat-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
          </div>
          <div class="cat-toolbar">
            <label class="cat-search">
              ${icon('search')}
              <input type="search" data-cat-search placeholder="${esc(t('settings.providers.catalog.searchPlaceholder'))}" value="${esc(query)}" autocomplete="off" spellcheck="false" autofocus />
              <button type="button" class="picker-clear${query ? '' : ' hidden'}" data-cat-clear aria-label="${esc(t('settings.providers.catalog.clearSearch'))}">${icon('x')}</button>
            </label>
            <div class="cat-tabs" role="tablist" aria-label="${esc(t('settings.providers.catalog.categoriesAria'))}">
              ${CATALOG_CATEGORIES.map((c) => `
                <button type="button" class="hub-pill${category === c.id ? ' active' : ''}" role="tab" aria-selected="${category === c.id}" data-cat-tab="${esc(c.id)}">${esc(c.label)} <span class="cat-tab-n">${esc(fmtNumber(counts[c.id] || 0))}</span></button>
              `).join('')}
            </div>
          </div>
          <div class="cat-grid" data-cat-grid></div>
          <div class="cat-foot">
            <span class="cat-foot-hint">${esc(t('settings.providers.catalog.footHint'))}</span>
            <button type="button" class="btn sm btn-ghost" data-cat-custom>${icon('plus')}${esc(t('settings.providers.addCustom'))}</button>
          </div>`
        renderGrid(box.querySelector('[data-cat-grid]'))
        return
      }

      const item = picked
      const existingList = findExistingCatalogProviders(item)
      const firstExisting = existingList[0] || null
      const existing = instanceMode === 'update' ? firstExisting : null
      const http = isHttp(item.kind)
      const needsKey = http && !item.local
      const previewModels = (item.models || []).slice(0, 6)
      const usesCliHtml = esc(t('settings.providers.catalog.usesCli', { command: '__CLI_CMD__' }))
        .replace('__CLI_CMD__', `<code class="mono" dir="ltr">${esc(item.command || item.kind)}</code>`)

      box.innerHTML = `
        <div class="modal-head cat-head">
          <div class="cat-connect-head">
            <button type="button" class="icon-btn sm" data-cat-back title="${esc(t('settings.providers.catalog.backTitle'))}" aria-label="${esc(t('common.back'))}">${icon('arrow-left')}</button>
            <span class="cat-logo"><img class="brand-logo brand-logo-lg" src="/assets/models/${esc(item.logo)}.svg" alt="" /></span>
            <div class="min-w-0">
              <h2 class="modal-title">${esc(item.name)}</h2>
              <p class="cat-head-sub">${esc(item.subtitle)}</p>
            </div>
          </div>
          <button type="button" class="close-orb" data-cat-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
        </div>
        <form class="cat-connect-body" data-cat-form autocomplete="off">
          ${firstExisting ? `
            <div class="cat-note" style="justify-content:space-between;flex-wrap:wrap">
              <span>${esc(tp('settings.providers.catalog.instances', existingList.length, { name: item.name }))}</span>
              <div class="seg" role="group" aria-label="${esc(t('settings.providers.catalog.instanceModeAria'))}">
                <button type="button" data-cat-mode="new" aria-pressed="${instanceMode === 'new'}">${esc(t('settings.providers.catalog.addNewAccount'))}</button>
                <button type="button" data-cat-mode="update" aria-pressed="${instanceMode === 'update'}">${esc(t('settings.providers.catalog.updateExisting', { name: firstExisting.name }))}</button>
              </div>
            </div>` : ''}
          ${item.supportsAccountAuth || item.slug === 'github-models' ? `
            <div class="cat-oauth-banner">
              <div class="grow">
                <div class="cat-cli-title">${esc(instanceMode === 'new' && firstExisting ? t('settings.providers.catalog.signInAdditional', { name: item.name }) : t('settings.providers.catalog.signInExisting', { name: item.name }))}</div>
                <p class="cat-cli-sub">${esc(!http && instanceMode === 'new' && firstExisting ? t('settings.providers.catalog.isolatedProfile') : t('settings.providers.catalog.authChoice'))}</p>
              </div>
              <button type="button" class="btn sm btn-light" data-cat-oauth ${busy ? 'disabled' : ''}>${esc(t('settings.providers.catalog.chooseAuth'))}</button>
            </div>
          ` : ''}
          ${needsKey ? `
            <div class="field">
              <div class="cat-label-row">
                <label for="cat-key">${esc(t('settings.providers.editor.apiKey'))}</label>
                ${item.keyUrl ? `<a class="cat-key-link" href="${esc(item.keyUrl)}" target="_blank" rel="noopener noreferrer">${esc(t('settings.providers.catalog.getKey'))} ${icon('world', 'ti-xs')}</a>` : ''}
              </div>
              <input id="cat-key" class="input mono" dir="ltr" type="password" data-cat-key value="${esc(draftKey)}" placeholder="${esc(existing?.hasApiKey ? t('settings.providers.editor.apiKeyStored') : (item.keyPlaceholder || 'sk-…'))}" autocomplete="new-password" spellcheck="false" />
            </div>
          ` : ''}
          ${http ? `
            <div class="cat-two-col">
              <div class="field">
                <label for="cat-name">${esc(t('settings.providers.catalog.displayName'))}</label>
                <input id="cat-name" class="input" dir="auto" data-cat-name value="${esc(draftName)}" placeholder="${esc(item.name)}" spellcheck="false" />
              </div>
              <div class="field">
                <label for="cat-url">${esc(t('settings.providers.catalog.endpointUrl'))}</label>
                <input id="cat-url" class="input mono" dir="ltr" data-cat-url value="${esc(draftUrl)}" placeholder="${esc(item.baseUrl || '')}" spellcheck="false" />
              </div>
            </div>
          ` : `
            <div class="field">
              <label for="cat-name">${esc(t('settings.providers.catalog.accountName'))}</label>
              <input id="cat-name" class="input" dir="auto" data-cat-name value="${esc(draftName)}" placeholder="${esc(nextProviderInstanceName(item.name))}" spellcheck="false" />
            </div>
            <div class="cat-cli-box">
              <div class="cat-cli-title">${usesCliHtml}</div>
              <p class="cat-cli-sub">${esc(firstExisting && instanceMode === 'new'
                ? t('settings.providers.catalog.isolatedCli')
                : authMeta(item.kind) ? t('settings.providers.catalog.afterAddSignIn') : t('settings.providers.catalog.afterAdd'))}</p>
            </div>
          `}
          ${previewModels.length ? `
            <div class="field">
              <span class="field-label">${esc(t('settings.providers.catalog.flagshipModels'))}</span>
              <div class="cat-model-chips">
                ${previewModels.map((m) => `<span class="cat-model-chip">${modelLogoHtml(m.id, m.label, item, 'brand-logo-xs')}<span dir="ltr">${esc(m.label || m.id)}</span></span>`).join('')}
              </div>
            </div>
          ` : ''}
          ${status ? `<div class="test-result ${status.ok ? 'ok' : 'bad'}">${icon(status.ok ? 'circle-check' : 'alert-triangle')}<span>${esc(status.detail)}</span></div>` : ''}
          <div class="cat-connect-actions">
            <button type="button" class="btn sm btn-ghost" data-cat-customize ${busy ? 'disabled' : ''}>${esc(t('settings.providers.catalog.customize'))}</button>
            <span class="grow"></span>
            <button type="button" class="btn sm btn-ghost" data-cat-back ${busy ? 'disabled' : ''}>${esc(t('common.back'))}</button>
            <button type="submit" class="btn sm btn-light" data-cat-connect ${busy ? 'disabled' : ''}>
              ${esc(busy ? t('settings.providers.catalog.connecting') : (http ? (item.local ? t('settings.providers.catalog.connectFetch') : t('settings.providers.catalog.connectVerify')) : t('settings.providers.add')))}
            </button>
          </div>
        </form>`
    }

    box.addEventListener('input', (e) => {
      if (e.target.matches('[data-cat-search]')) {
        query = e.target.value
        box.querySelector('[data-cat-clear]')?.classList.toggle('hidden', !query)
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
      } else if (e.target.matches('[data-cat-key]')) {
        draftKey = e.target.value
      } else if (e.target.matches('[data-cat-url]')) {
        draftUrl = e.target.value
      } else if (e.target.matches('[data-cat-name]')) {
        draftName = e.target.value
      }
    })

    box.addEventListener('submit', (e) => {
      if (e.target.matches('[data-cat-form]')) {
        e.preventDefault()
        connectPicked({ testAfter: true })
      }
    })

    box.addEventListener('click', (e) => {
      if (e.target.closest('[data-cat-close]')) { catModal?.close(); return }
      if (e.target.closest('[data-cat-clear]') || e.target.closest('[data-cat-reset]')) {
        query = ''
        const inp = box.querySelector('[data-cat-search]')
        if (inp) { inp.value = ''; inp.focus() }
        box.querySelector('[data-cat-clear]')?.classList.add('hidden')
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
        return
      }
      const tabBtn = e.target.closest('[data-cat-tab]')
      if (tabBtn) {
        category = tabBtn.dataset.catTab || 'all'
        box.querySelectorAll('[data-cat-tab]').forEach((b) => {
          const onTab = b.dataset.catTab === category
          b.classList.toggle('active', onTab)
          b.setAttribute('aria-selected', String(onTab))
        })
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
        return
      }
      const pickBtn = e.target.closest('[data-cat-pick]')
      if (pickBtn) {
        const item = OFFICIAL_PROVIDERS.find((x) => x.slug === pickBtn.dataset.catPick)
        if (item) selectProvider(item)
        return
      }
      if (e.target.closest('[data-cat-back]')) {
        picked = null
        status = null
        renderCatalog()
        requestAnimationFrame(() => box.querySelector('[data-cat-search]')?.focus({ preventScroll: true }))
        return
      }
      const modeBtn = e.target.closest('[data-cat-mode]')
      if (modeBtn && picked) {
        instanceMode = modeBtn.dataset.catMode === 'update' ? 'update' : 'new'
        const existingList = findExistingCatalogProviders(picked)
        const firstExisting = existingList[0] || null
        draftName = instanceMode === 'update' && firstExisting ? firstExisting.name : nextProviderInstanceName(picked.name)
        renderCatalog()
        return
      }
      if (e.target.closest('[data-cat-oauth]') && picked) {
        addAndOpenAuthFlow(picked)
        return
      }
      if (e.target.closest('[data-cat-customize]') && picked) {
        const item = picked
        const existingList = findExistingCatalogProviders(item)
        const existing = instanceMode === 'update' ? (existingList[0] || null) : null
        catModal?.close()
        editor = editorFromCatalog(item, existing, draftKey, draftUrl)
        if (draftName.trim()) editor.name = draftName.trim()
        renderBody()
        body.querySelector(isHttp(item.kind) ? '#pf-key' : '#pf-name')?.focus()
        return
      }
      if (e.target.closest('[data-cat-custom]')) {
        catModal?.close()
        editor = editorFrom(null)
        renderBody()
        body.querySelector('#pf-name')?.focus()
      }
    })

    const offCatLocale = on('locale', () => {
      catModal?.setLabel(t('settings.providers.catalog.title'))
      renderCatalog()
    })
    renderCatalog()
    catModal = openModal(box, {
      label: t('settings.providers.catalog.title'),
      onClose: () => { offCatLocale() },
    })
  }

  async function handleAccountAction(p, act, aid, btn) {
    if (act === 'add-another') {
      if (!isHttp(p.kind)) {
        authBusy.add(p.id)
        renderBody()
        try {
          const nextName = nextProviderInstanceName(p.name)
          const saved = await api.upsertProvider({
            id: null,
            name: nextName,
            kind: p.kind,
            enabled: true,
            baseUrl: null,
            apiKey: null,
            command: p.command || null,
            args: p.args || [],
            models: p.models || [],
          })
          if (saved) {
            state.providers.push(saved)
            toast(t('settings.providers.toast.profileCreated', { name: bidi(saved.name) }), 'ok', 4200)
            renderBody()
            openAuthFlowModal(saved, { mode: 'connect' })
          }
        } catch (err) {
          toast(t('settings.providers.toast.profileFailed', { error: bidi(err.message) }), 'error')
        } finally {
          authBusy.delete(p.id)
          renderBody()
        }
        return
      }
      openAuthFlowModal(p, { mode: 'switch' })
      return
    }
    if (act === 'switch') {
      openAuthFlowModal(p, { mode: 'switch' })
      return
    }
    if (act === 'reconnect') {
      const active = (p.accounts || []).find((a) => a.id === aid) || (p.accounts || [])[0]
      openAuthFlowModal(p, { mode: 'reconnect', initialMethodId: active?.methodId || null })
      return
    }
    if (act === 'disconnect') {
      if (!armed(btn, esc(t('settings.providers.account.confirmDisconnect')))) return
      authBusy.add(p.id)
      renderBody()
      try {
        await api.disconnectProviderAccount(p.id, aid)
        toast(t('settings.providers.toast.disconnected', { name: bidi(p.name) }), 'ok')
      } catch (err) {
        toast(t('settings.providers.toast.disconnectFailed', { error: bidi(err.message) }), 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
      return
    }
    if (act === 'activate') {
      authBusy.add(p.id)
      renderBody()
      try {
        await api.activateProviderAccount(p.id, aid)
        toast(t('settings.providers.toast.switched', { name: bidi(p.name) }), 'ok')
      } catch (err) {
        toast(t('settings.providers.toast.switchFailed', { error: bidi(err.message) }), 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
      return
    }
    if (act === 'test') {
      authBusy.add(p.id)
      renderBody()
      try {
        const res = await api.testProviderAccount(p.id, aid)
        const msg = res?.detail
          ? redactEmailsPlain(res.detail)
          : (res?.ok ? t('settings.providers.toast.verified', { name: bidi(p.name) }) : t('settings.providers.toast.checkFailed'))
        toast(msg, res?.ok ? 'ok' : 'error')
      } catch (err) {
        toast(t('settings.providers.toast.testFailed', { error: bidi(err.message) }), 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
    }
  }

  async function cancelLogin(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      await api.cancelProviderAuth(p.id)
      toast(t('settings.providers.toast.signInCancelled'), 'info')
    } catch (err) {
      toast(t('settings.providers.toast.cancelFailed', { error: bidi(err.message) }), 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  async function logoutProv(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      const res = await api.logoutProvider(p.id)
      toast(res?.ok ? t('settings.providers.toast.signedOut', { name: bidi(p.name) }) : (res?.detail || t('settings.providers.toast.signOutFailed')), res?.ok ? 'ok' : 'error')
    } catch (err) {
      toast(t('settings.providers.toast.signOutFailedWith', { error: bidi(err.message) }), 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  async function refreshAuth(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      const res = await api.refreshProviderAuth(p.id)
      if (res?.state === 'signed-in') {
        toast(t('auth.toast.connected', { name: bidi(p.name) }), 'ok')
      } else {
        toast(t('settings.providers.toast.notSignedIn', { name: bidi(p.name) }), 'info')
      }
    } catch (err) {
      toast(t('settings.providers.toast.statusFailed', { error: bidi(err.message) }), 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  function updateAuthInPlace(pid) {
    if (!modal || state.ui.settingsTab !== 'providers') return
    if (!editor) { renderBody(); return }
    const p = providerById(pid)
    const card = body.querySelector(`[data-pid="${CSS.escape(pid)}"]`)
    if (!card || !p) return
    const st = providerStatus(p)
    const badge = card.querySelector('[data-prov-badge]')
    if (badge) { badge.className = `badge ${st.cls}`; badge.textContent = st.label }
    const sub = card.querySelector('[data-prov-sub]')
    if (sub) {
      sub.title = redactEmailsPlain(cleanAccountText(p.statusDetail || ''))
      sub.innerHTML = providerSubHtml(p)
    }
    const slot = card.querySelector('[data-prov-auth]')
    if (slot) {
      const next = el(authPanelHtml(p, editor.kind))
      if (next) slot.replaceWith(next)
    }
  }

  function onProvidersUpdate() {
    for (const p of state.providers) {
      const prev = prevAuthState.get(p.id)
      if (prev === 'pending' && p.authState === 'signed-in') {
        toast(t('settings.providers.toast.signedIn', { name: bidi(p.name) }), 'ok')
      }
      prevAuthState.set(p.id, p.authState)
    }
    if (!modal) return
    const tab = state.ui.settingsTab
    if (tab === 'providers' && editor) {
      if (editor.id) updateAuthInPlace(editor.id)
      return
    }
    if (!navFilter) renderBody()
  }

  function refresh() {
    if (!modal) return
    const tab = state.ui.settingsTab
    if (navFilter) return
    if (tab === 'providers' && editor) return
    if (tab === 'agents' && customInstructionsDirty) return
    renderBody()
  }

  on('ui', (patch) => {
    if ('settings' in patch || 'settingsTab' in patch) {
      if (state.ui.settings) open(state.ui.settingsTab)
      else close()
    }
  })
  on('providers', onProvidersUpdate)
  on('projects', () => { if (modal && !navFilter && state.ui.settingsTab === 'projects') renderBody() })
  on('sshHosts', () => { if (modal && !navFilter && state.ui.settingsTab === 'connections') renderBody() })
  on('settings', refresh)
  on('locale', () => {
    if (!modal || !shell) return
    const prevScroll = body ? body.scrollTop : 0
    const wasSearchFocused = document.activeElement === searchInput
    const searchSelStart = wasSearchFocused ? searchInput.selectionStart : null
    const searchSelEnd = wasSearchFocused ? searchInput.selectionEnd : null
    syncShellChrome()
    renderAll()
    if (body) body.scrollTop = prevScroll
    if (wasSearchFocused && searchInput) {
      searchInput.focus({ preventScroll: true })
      try { searchInput.setSelectionRange(searchSelStart, searchSelEnd) } catch { /* ignore */ }
    }
  })
  on('update', (u) => {
    updateInfo = u
    if (modal && !navFilter && state.ui.settingsTab === 'maintenance') renderBody()
  })
  on('connection', () => { renderNav(); refresh() })
}
