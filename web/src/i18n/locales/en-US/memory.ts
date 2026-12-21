export default {
  'system.memory.title': 'Memory and cache',
  'system.memory.tabSelect': 'Memory and cache content',
  'system.memory.tabProcess': 'Process memory',
  'system.memory.tabCache': 'Search cache',
  'system.memory.overviewTitle': 'Process memory overview',
  'system.memory.overviewHint': 'Current process memory readings and last sampling time.',
  'system.memory.description':
    'Shows memory readings for the current process and search cache usage; Linux and Windows read system counters directly, other platforms return empty values.',
  'system.memory.autoRefresh': 'Auto refresh',
  'system.memory.unsupported':
    'The current platform ({platform}) does not support process memory collection, only search cache counters are shown.',
  'system.memory.unknownPlatform': 'unknown',
  'system.memory.rss': 'Resident memory (RSS)',
  'system.memory.peakRssHint': 'Historical peak {value}',
  'system.memory.virtual': 'Virtual memory',
  'system.memory.dataHint': 'Data segment {value}',
  'system.memory.cacheEntries': 'Search cache entries',
  'system.memory.cacheLimitHint': 'Limit {value}',
  'system.memory.platform': 'Platform',
  'system.memory.sampledHint': 'Last sampled {time}',
  'system.memory.cacheTitle': 'Search cache usage',
  'system.memory.cacheDescription':
    'Entries are evicted least-recently-used first once the cache nears its limit; hit rate degrades beyond 512 entries.',
  'system.memory.cacheUsagePrefix': 'Using {used} / {max} entries ({percent}%); to change the cache limit edit ',
  'system.memory.cacheUsageMid': ' (environment variable ',
  'system.memory.cacheUsageSuffix': ') and restart.'
};
