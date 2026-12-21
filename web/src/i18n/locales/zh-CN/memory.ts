export default {
  'system.memory.title': '内存与缓存',
  'system.memory.tabSelect': '内存与缓存内容',
  'system.memory.tabProcess': '进程内存',
  'system.memory.tabCache': '检索缓存',
  'system.memory.overviewTitle': '进程内存概览',
  'system.memory.overviewHint': '当前进程的内存读数与最近采样时间。',
  'system.memory.description':
    '展示当前进程的内存读数与检索缓存占用；Linux、Windows 直接读取系统计数器，其他平台返回空值。',
  'system.memory.autoRefresh': '自动刷新',
  'system.memory.unsupported':
    '当前平台 {platform} 不支持进程内存采集，仅展示检索缓存计数。',
  'system.memory.unknownPlatform': '未知',
  'system.memory.rss': '常驻内存 RSS',
  'system.memory.peakRssHint': '历史峰值 {value}',
  'system.memory.virtual': '虚拟内存',
  'system.memory.dataHint': '数据段 {value}',
  'system.memory.cacheEntries': '检索缓存条目',
  'system.memory.cacheLimitHint': '上限 {value}',
  'system.memory.platform': '运行平台',
  'system.memory.sampledHint': '最近采样 {time}',
  'system.memory.cacheTitle': '检索缓存占用',
  'system.memory.cacheDescription': '缓存条目接近上限时按最近最少使用淘汰，超过 512 条后命中率会下降。',
  'system.memory.cacheUsagePrefix': '占用 {used} / {max} 条（{percent}%）；调整缓存上限需修改配置 ',
  'system.memory.cacheUsageMid': '（环境变量 ',
  'system.memory.cacheUsageSuffix': '）后重启。'
};
