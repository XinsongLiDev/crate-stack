import {
  defineConfig,
  presetAttributify,
  presetWind3,
  transformerDirectives,
  transformerVariantGroup
} from 'unocss';

/**
 * UnoCSS 配置：前端样式全部由工具类与 shortcuts 生成，不再手写组件样式。
 *
 * 约定：
 * - 颜色一律走 CSS 变量（`--app-*` 主题令牌、`--el-*` Element Plus 令牌），
 *   因此深色模式只需切换 `html.dark`，无需为每套主题重新生成工具类。
 * - spacing 固定 4px 刻度，布局间距只用 4/8/12/16/20/24px（1/2/3/4/5/6），
 *   不再暴露 2/6/10/14/18px 这类随手档位。
 * - 圆角只保留 6px（小标签）、8px（控件）、12px（卡片/弹窗）三档。
 * - 设计系统的语义类（`.page-card`、`.section-bar` 等）在这里定义成 shortcuts，
 *   模板继续用语义类名，页面内不再写 `<style scoped>`。
 */
export default defineConfig({
  presets: [presetAttributify(), presetWind3()],
  transformers: [transformerDirectives(), transformerVariantGroup()],
  // Vue 过渡类由运行时拼装，源码里只出现 `name="fade-transform"`，需显式保留。
  safelist: [
    'fade-transform-enter-active',
    'fade-transform-leave-active',
    'fade-transform-enter-from',
    'fade-transform-leave-to'
  ],
  theme: {
    breakpoints: {
      sm: '640px',
      md: '768px',
      lg: '1024px',
      xl: '1280px',
      '2xl': '1536px'
    },
    spacing: {
      0: '0px',
      px: '1px',
      1: '4px',
      2: '8px',
      3: '12px',
      4: '16px',
      5: '20px',
      6: '24px',
      7: '28px',
      8: '32px',
      9: '36px',
      10: '40px',
      11: '44px',
      12: '48px',
      14: '56px',
      16: '64px',
      20: '80px',
      24: '96px',
      28: '112px',
      32: '128px',
      36: '144px',
      40: '160px',
      44: '176px',
      48: '192px',
      52: '208px',
      56: '224px',
      60: '240px',
      64: '256px',
      72: '288px',
      80: '320px',
      96: '384px'
    },
    borderRadius: {
      none: '0px',
      sm: '6px',
      DEFAULT: '8px',
      md: '8px',
      lg: '12px',
      xl: '12px',
      full: '9999px'
    },
    boxShadow: {
      DEFAULT: 'var(--app-shadow-sm)',
      sm: 'var(--app-shadow-sm)',
      md: 'var(--app-shadow-md)',
      lg: 'var(--app-shadow-lg)'
    },
    fontFamily: {
      mono: "'JetBrains Mono', 'SFMono-Regular', Consolas, monospace"
    },
    colors: {
      // 项目自有语义色，全部映射到 index.css 里的 --app-* 令牌。
      app: {
        shell: 'var(--app-shell-bg)',
        surface: 'var(--app-surface-bg)',
        subtle: 'var(--app-surface-subtle)',
        border: 'var(--app-surface-border)',
        title: 'var(--app-text-title)',
        body: 'var(--app-text-body)',
        muted: 'var(--app-text-muted)',
        'table-head': 'var(--app-table-head-bg)',
        'table-head-text': 'var(--app-table-head-text)',
        'menu-active': 'var(--app-menu-active-bg)',
        drawer: 'var(--app-drawer-bg)',
        'code-bg': 'var(--app-code-bg)',
        'code-text': 'var(--app-code-text)',
        inverse: 'var(--app-text-inverse)'
      },
      // Element Plus 令牌，组件内部配色与主题保持一致。
      el: {
        primary: 'var(--el-color-primary)',
        success: 'var(--el-color-success)',
        warning: 'var(--el-color-warning)',
        danger: 'var(--el-color-danger)',
        info: 'var(--el-color-info)',
        title: 'var(--el-text-color-primary)',
        regular: 'var(--el-text-color-regular)',
        secondary: 'var(--el-text-color-secondary)',
        placeholder: 'var(--el-text-color-placeholder)',
        disabled: 'var(--el-text-color-disabled)',
        fill: 'var(--el-fill-color)',
        'fill-light': 'var(--el-fill-color-light)',
        border: 'var(--el-border-color)',
        'border-light': 'var(--el-border-color-light)',
        'border-lighter': 'var(--el-border-color-lighter)',
        overlay: 'var(--el-bg-color-overlay)'
      }
    }
  },
  shortcuts: {
    /* ===================== 应用外壳 ===================== */
    'app-wrapper': 'relative h-full w-full bg-app-shell',
    'sidebar-container':
      'fixed top-4 left-4 z-[1001] w-[200px] h-[calc(100vh-32px)] overflow-hidden border border-app-border rounded-lg bg-app-surface shadow-md transition-[width] duration-[280ms] [&.is-collapsed]:w-[70px] [&.is-mobile]:fixed [&.is-mobile]:inset-y-0 [&.is-mobile]:left-0 [&.is-mobile]:top-0 [&.is-mobile]:z-[1002] [&.is-mobile]:h-screen [&.is-mobile]:w-[240px] [&.is-mobile]:rounded-none [&.is-mobile]:border-y-0 [&.is-mobile]:border-l-0 [&.is-mobile]:-translate-x-full [&.is-mobile]:transition-transform [&.is-mobile]:duration-200 [&.is-mobile.is-open]:translate-x-0 [&.is-mobile.is-open]:shadow-lg',
    'main-container':
      'relative flex min-w-0 flex-col h-screen ml-[232px] transition-[margin] duration-[280ms] [&.is-collapsed]:ml-[102px] [&.is-mobile]:ml-0',
    'layout-header': 'relative z-[9] flex min-w-0 flex-none flex-col gap-2 px-4 pt-4',
    'app-main': 'relative flex-1 min-h-0 min-w-0 overflow-y-auto p-4',
    'drawer-bg': 'fixed inset-0 z-[1000] bg-app-drawer',
    'sidebar-logo':
      'flex items-center gap-2 h-14 px-4 overflow-hidden whitespace-nowrap border-b border-app-border',
    'logo-mark':
      'flex items-center justify-center w-8 h-8 flex-[0_0_32px] rounded bg-[var(--app-logo-bg)] text-app-inverse font-700 text-[13px]',
    'logo-title': 'text-[15px] font-600 text-app-title',
    'sidebar-menu':
      'h-[calc(100%-56px)] border-r-0 p-2 [&_.el-menu-item]:h-11 [&_.el-menu-item]:leading-[44px] [&_.el-menu-item]:mb-1 [&_.el-menu-item]:rounded [&_.el-sub-menu\\_\\_title]:h-11 [&_.el-sub-menu\\_\\_title]:leading-[44px] [&_.el-sub-menu\\_\\_title]:mb-1 [&_.el-sub-menu\\_\\_title]:rounded [&_.el-menu-item.is-active]:bg-app-menu-active [&_.el-menu-item.is-active]:text-el-primary [&_.el-menu-item.is-active]:font-600',
    navbar:
      'flex items-center justify-between gap-2 h-[52px] px-3 border border-app-border rounded-lg bg-app-surface shadow-sm',
    'navbar-left': 'flex flex-1 items-center gap-2 min-w-0',
    'navbar-right': 'flex flex-none items-center gap-2',
    'navbar-title': 'text-[15px] font-600 text-app-title',
    'tags-view':
      'flex items-center gap-2 h-11 md:h-[38px] px-2 border border-app-border rounded-lg bg-app-surface shadow-sm',

    /* ===================== 页面通用容器 ===================== */
    'page-container': 'flex flex-col gap-4',
    'page-card':
      'border border-app-border rounded-lg bg-app-surface shadow-sm [&_.el-card\\_\\_header]:px-4 [&_.el-card\\_\\_header]:py-4 [&_.el-card\\_\\_header]:border-b [&_.el-card\\_\\_header]:border-app-border [&_.el-card\\_\\_body]:p-4',
    'panel-heading':
      'flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between sm:gap-4 [&>div:first-child]:min-w-0 [&>div:first-child]:flex-1 [&>div:last-child]:min-w-0 [&>.toolbar-actions]:w-full sm:[&>.toolbar-actions]:w-auto [&_h1]:mt-1 [&_h1]:mb-0 [&_h1]:text-[15px] [&_h1]:font-600 [&_h1]:text-app-title [&_p]:mt-1 [&_p]:mb-0 [&_p]:text-xs [&_p]:text-app-muted',
    'panel-kicker': 'block text-xs tracking-[0.08em] uppercase text-app-muted',
    'toolbar-actions': 'flex items-center gap-2 flex-wrap min-w-0',
    'section-bar':
      'flex flex-col gap-3 mb-4 sm:flex-row sm:items-start sm:justify-between [&_.section-text]:min-w-0 [&_.section-text]:flex-1 [&_.section-text_h2]:m-0 [&_.section-text_h2]:text-sm [&_.section-text_h2]:font-600 [&_.section-text_h2]:text-app-title [&_.section-text_p]:mt-1 [&_.section-text_p]:mb-0 [&_.section-text_p]:text-xs [&_.section-text_p]:text-app-muted [&_.toolbar-actions]:w-full sm:[&_.toolbar-actions]:w-auto [&_.toolbar-actions]:justify-start sm:[&_.toolbar-actions]:justify-end',
    'form-actions':
      'flex flex-wrap items-center gap-2 mt-3 [&>.field-hint]:flex-[0_0_100%] [&>.field-hint]:ml-0',
    'result-block': 'mt-4',
    'field-inline': 'inline-flex flex-wrap items-center gap-2 max-w-full',
    'field-label': 'text-xs text-app-muted',
    'field-hint': 'text-xs text-app-muted ml-2',
    'field-unit': 'ml-2 text-xs text-app-muted whitespace-nowrap',
    'version-hint': 'float-right ml-4 text-xs text-el-placeholder',
    'version-empty': 'block p-3 text-xs text-el-secondary text-center',
    'picker-stack': 'flex flex-col gap-3 mb-3 sm:flex-row sm:items-center [&>*]:min-w-0 [&>*]:max-w-full',
    'picker-label': 'flex-none basis-[72px] text-xs text-app-muted',
    'session-bar': 'flex items-center flex-wrap gap-2 mt-3',
    'metric-grid': 'grid gap-3 grid-cols-[repeat(auto-fit,minmax(200px,1fr))]',
    'metric-card': 'px-4 py-4 rounded-lg bg-app-subtle',
    'metric-label': 'text-xs text-app-muted',
    'metric-value': 'mt-2 text-[26px] font-600 text-app-title leading-[1.2]',
    'metric-hint': 'mt-2 text-xs text-app-muted',
    'row-actions': 'inline-flex items-center justify-center gap-1',
    'text-muted': 'text-app-muted',
    mono: 'font-mono text-xs',
    'danger-text': 'text-el-danger',
    'page-tabs': '[&_.el-tabs\\_\\_header]:mb-4',
    'query-form': '[&_.el-form-item]:mb-4',
    'filter-grid': 'grid gap-x-4 grid-cols-1 md:grid-cols-2 xl:grid-cols-3 [&_.el-form-item]:mb-4 [&_.el-form-item]:!mr-0 [&_.el-form-item]:w-full [&_.el-form-item]:min-w-0 [&_.el-form-item_.el-input]:w-full [&_.el-form-item_.el-select]:w-full',

    /* ===================== 通用列表与代码块 ===================== */
    pager: 'flex justify-end mt-3',
    mb: 'mb-3',
    'json-block':
      'm-0 p-3 overflow-auto bg-el-fill-light rounded font-mono text-xs leading-[1.6] whitespace-pre-wrap break-all',
    'code-block':
      'mt-3 px-4 py-3 max-h-[320px] overflow-auto rounded bg-app-code-bg text-app-code-text font-mono text-xs leading-[1.6] whitespace-pre-wrap break-all',
    'log-block': 'max-h-[520px] overflow-auto whitespace-pre-wrap break-all',
    hint: 'mt-3',
    'matrix-toolbar': 'mb-2',
    'text-muted-inline': 'text-el-secondary text-xs ml-1',
    'tag-gap': 'ml-2',

    /* ===================== 侧栏与顶栏 ===================== */
    'sidebar-empty': 'p-4 text-el-secondary text-xs text-center',
    'navbar-user':
      'inline-flex items-center justify-center gap-2 min-h-11 min-w-11 px-2 cursor-pointer text-sm text-el-regular border-0 bg-transparent rounded focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--el-color-primary)] md:min-h-8 md:min-w-8',
    'navbar-icon-btn':
      'inline-flex items-center justify-center h-11 min-w-11 px-2 rounded text-el-regular border-0 bg-transparent cursor-pointer transition-colors duration-200 hover:bg-el-fill-light focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--el-color-primary)] md:h-8 md:min-w-8',
    'navbar-lang': 'text-xs font-600 tracking-[0.5px]',

    /* ===================== 页签（TagsView） ===================== */
    'tags-scroll':
      'flex items-center gap-2 flex-1 min-w-0 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden',
    'tag-item':
      'inline-flex items-center gap-1 h-9 px-2 rounded-lg border border-transparent bg-el-fill-light text-el-regular text-xs cursor-pointer whitespace-nowrap select-none transition-all duration-150 hover:bg-app-menu-active focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--el-color-primary)] [&.is-active]:bg-app-menu-active [&.is-active]:border-el-primary [&.is-active]:text-el-primary',
    'tag-close':
      'relative inline-flex items-center justify-center w-8 h-8 p-0 border-0 bg-transparent text-current cursor-pointer rounded-full transition-colors hover:bg-el-border-light before:absolute before:-inset-1.5 before:content-[""] md:before:hidden focus-visible:outline-2 focus-visible:outline-[var(--el-color-primary)] [&_.el-icon]:text-sm',
    'tags-action': 'flex-none ml-2',
    'tags-action-btn':
      'inline-flex items-center justify-center w-11 h-11 rounded text-el-secondary border-0 bg-transparent cursor-pointer hover:bg-el-fill focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--el-color-primary)] md:w-8 md:h-8',
    'tags-contextmenu':
      'fixed z-[3000] m-0 px-0 py-2 min-w-[150px] list-none bg-el-overlay border border-el-border-light rounded shadow-[var(--el-box-shadow-light)] [&_li]:flex [&_li]:items-center [&_li]:gap-2 [&_li]:px-4 [&_li]:h-8 [&_li]:text-[13px] [&_li]:text-el-regular [&_li]:cursor-pointer [&_li:hover]:bg-el-fill-light [&_li:hover]:text-el-primary [&_li.is-disabled]:text-el-disabled [&_li.is-disabled]:cursor-not-allowed [&_li.is-disabled:hover]:bg-transparent [&_li.is-disabled:hover]:text-el-disabled [&_li.is-divided]:mt-1 [&_li.is-divided]:border-t [&_li.is-divided]:border-el-border-lighter [&_li.is-divided]:pt-1 [&_li.is-divided]:h-9',

    /* ===================== 下载进度浮层 ===================== */
    'download-progress':
      'fixed right-6 bottom-6 z-[2200] w-80 px-4 py-3 rounded border border-el-border-lighter bg-el-overlay shadow-[var(--el-box-shadow-light)]',
    'download-item': '[&+.download-item]:mt-3',
    'download-title': 'flex justify-between gap-3 mb-2 text-xs',
    'download-name': 'overflow-hidden whitespace-nowrap text-ellipsis',
    'download-bytes': 'flex-none text-el-secondary',

    /* ===================== 角色与权限树 ===================== */
    'role-cell': 'flex flex-col gap-1',
    'role-name': 'font-600',
    'permission-tree-toolbar': 'flex flex-wrap items-center gap-x-4 gap-y-1 w-full mb-2',
    'permission-tree-count': 'ml-auto text-el-secondary text-xs',
    'permission-tree':
      'w-full max-h-[300px] px-2 py-2 overflow-auto border border-el-border-lighter rounded [&_.el-tree-node\\_\\_content]:h-auto [&_.el-tree-node\\_\\_content]:min-h-[30px] [&_.el-tree-node.is-group-static_.el-checkbox]:hidden',
    'permission-node':
      'flex items-center gap-2 min-h-[28px] leading-[1.5] [&.is-group>_.permission-node-name]:font-600 [&.is-owned>_.permission-node-icon]:text-el-success [&.is-owned>_.permission-node-name]:text-el-title',
    'permission-node-name': 'flex-none whitespace-nowrap',
    'permission-node-meta': 'flex-none text-el-secondary text-xs',
    'permission-node-desc':
      'min-w-0 overflow-hidden text-el-secondary text-xs text-ellipsis whitespace-nowrap',
    'permission-node-icon': 'flex-none text-el-placeholder text-sm',

    /* ===================== 用户列表 ===================== */
    'user-cell': 'flex flex-col gap-1',
    'user-name': 'font-600',

    /* ===================== 平台选择器 ===================== */
    'platform-picker': 'w-full [&_.el-cascader]:w-full [&.is-disabled]:cursor-not-allowed',
    'platform-picker-popper':
      'w-[960px] max-w-[calc(100vw-32px)] max-lg:w-[calc(100vw-32px)] [&_.el-cascader-panel]:w-full [&_.el-cascader-panel>_.el-cascader-menu]:flex-[0_0_262px] [&_.el-cascader-panel>_.el-cascader-menu]:min-w-0 [&_.el-cascader-panel>_.el-cascader-menu:nth-child(2)]:flex-basis-[234px] [&_.el-cascader-panel>_.el-cascader-menu:nth-child(3)]:flex-[1_1_auto] [&_.el-cascader-menu\\_\\_wrap.el-scrollbar\\_\\_wrap]:h-[400px] [&_.el-cascader\\_\\_suggestion-wrap]:max-h-[400px] [&_.el-cascader\\_\\_suggestion-item]:h-auto [&_.el-cascader\\_\\_suggestion-item]:min-h-[34px] [&_.el-cascader\\_\\_suggestion-item]:px-4 [&_.el-cascader\\_\\_header]:px-3 [&_.el-cascader\\_\\_header]:py-2 [&_.el-cascader\\_\\_footer]:px-3 [&_.el-cascader\\_\\_footer]:py-2',
    'platform-node': 'flex flex-1 items-center gap-2 min-w-0',
    'platform-node-label': 'flex-none whitespace-nowrap',
    'platform-node-triple':
      'flex-1 min-w-0 overflow-hidden font-mono text-xs text-el-secondary text-ellipsis whitespace-nowrap',
    'platform-node-count': 'ml-auto text-xs text-el-placeholder',
    'platform-node-tag': 'ml-auto',
    'platform-suggest': 'flex flex-1 items-center gap-2 min-w-0',
    'platform-suggest-main': 'flex-[0_1_auto] overflow-hidden text-ellipsis whitespace-nowrap',
    'platform-suggest-triple':
      'flex-1 overflow-hidden font-mono text-xs text-el-secondary text-ellipsis whitespace-nowrap',
    'platform-empty': 'py-4 text-xs text-el-secondary text-center',
    'platform-head': 'flex flex-wrap items-center gap-2',
    'platform-head-label': 'text-xs text-el-secondary',
    'platform-head-item': 'text-xs',
    'platform-head-hint': 'ml-auto text-xs text-el-placeholder',
    'platform-foot': 'flex items-center gap-3',
    'platform-foot-count': 'text-xs text-el-regular',
    'platform-foot-total': 'text-xs text-el-placeholder',
    'platform-foot-spacer': 'flex-1',

    /* ===================== 文件选择与传输 ===================== */
    // 注意：`file-*` 前缀会被 UnoCSS 当成 file: variant，故改用 filepicker-*。
    filepicker: 'flex items-center flex-wrap gap-2',
    'filepicker-input': 'hidden',
    'filepicker-summary': 'text-xs text-el-title break-all [&.is-empty]:text-el-secondary',
    'import-source': 'mb-3',
    'platform-field': 'w-full',
    'platform-field-body': 'flex flex-col gap-2 w-full min-w-0',

    /* ===================== 仓库成员 ===================== */
    'add-member': 'w-full',

    /* ===================== 拖动排序列表 ===================== */
    'drag-list': 'flex flex-col gap-2',
    'drag-item':
      'flex items-center gap-2 px-3 py-2 rounded border border-app-border bg-app-surface transition-colors duration-150 [&.is-drop-target]:border-el-primary [&.is-dragging]:opacity-60',
    'drag-handle': 'flex-none cursor-grab text-el-secondary select-none',
    'drag-index': 'flex-none w-5 text-center text-xs text-app-muted',
    'drag-body': 'flex flex-1 items-center gap-2 min-w-0',
    'drag-actions': 'flex flex-none items-center gap-1',

    /* ===================== 其他 ===================== */
    'role-hint': 'ml-2 text-el-secondary text-xs',
    'core-grid': 'grid gap-y-2 gap-x-4 grid-cols-[repeat(auto-fill,minmax(240px,1fr))]',
    'core-item': 'flex items-center gap-2 [&_.el-progress]:flex-1',
    'core-label': 'min-w-14 text-[13px] text-el-secondary',
    'event-tag': 'm-0 mr-1 mb-1',
    'reason-list': 'flex flex-col gap-1',
    'reason-item': 'text-xs text-el-regular',
    'shortcut-grid': 'grid grid-cols-[repeat(auto-fit,minmax(150px,1fr))] gap-2',
    shortcut: 'justify-start h-11 !ml-0',

    /* ===================== 接口文档 ===================== */
    'docs-section': 'mt-4',
    'docs-section-title': 'mb-2 text-xs font-600 text-app-title',
    'docs-path': 'font-mono text-xs break-all',
    'docs-frame':
      'w-full h-[calc(100vh-340px)] min-h-[520px] border border-app-border rounded-md bg-app-surface',

    /* ===================== Vue 过渡类 ===================== */
    'fade-transform-enter-active': 'transition-all duration-200',
    'fade-transform-leave-active': 'transition-all duration-200',
    'fade-transform-enter-from': 'opacity-0 translate-x-[-12px]',
    'fade-transform-leave-to': 'opacity-0 translate-x-3'
  }
});
