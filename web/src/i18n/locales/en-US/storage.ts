export default {
  'system.storage.title': 'Local storage',
  'system.storage.tabSelect': 'Local storage content',
  'system.storage.tabOverview': 'Capacity overview',
  'system.storage.tabDirs': 'Directory details',
  'system.storage.overviewTitle': 'Storage capacity overview',
  'system.storage.overviewHint': 'Storage root usage, file system capacity and registered bytes.',
  'system.storage.description':
    'By default only the file system capacity and database-registered bytes are read: one statvfs call plus one aggregate query, with no disk traversal. Run a deep scan when you need the real directory usage on disk and orphaned files.',
  'system.storage.deepScan': 'Deep scan',
  'system.storage.autoRefresh': 'Auto refresh',
  'system.storage.truncatedAlert':
    'Some directories exceeded the traversal budget (at most 200000 entries and 12 levels per run), so the totals may be understated; retry with a smaller directory to get complete results.',
  'system.storage.rootUsage': 'Actual storage root usage',
  'system.storage.notScanned': 'Not scanned',
  'system.storage.managedHint': '{bytes} from cargo and rustup',
  'system.storage.managedHintEmpty': 'Run a deep scan to see the real byte count',
  'system.storage.fsUsed': 'File system used',
  'system.storage.fsHint': '{total} in total, {available} available',
  'system.storage.dbBytes': 'Registered bytes',
  'system.storage.dbBytesHint': 'The four registration tables, deduplicated by storage path',
  'system.storage.unregistered': 'Unregistered disk usage',
  'system.storage.unregisteredHint': 'Actual cargo + rustup bytes minus registered bytes',
  'system.storage.modeFast':
    'Low IO mode: only file system capacity and registered bytes are read, no disk traversal (took {duration} ms);',
  'system.storage.modeCached': 'Deep scan served from the server cache (generated at {time}, took {duration} ms);',
  'system.storage.modeScan': 'Deep scan took {duration} ms and finished at {time};',
  'system.storage.storageRootPrefix': 'Storage root: ',
  'system.storage.storageRootSuffix': '.',
  'system.storage.cacheNotePrefix': 'Results are cached per ',
  'system.storage.cacheNoteSuffix': '; click "Deep scan" again when you need fresh data.',
  'system.storage.fsTitle': 'File system capacity',
  'system.storage.fsDescription':
    'Overall usage of the mount point hosting the storage root; the same measurement as the disk capacity on the Metrics page, and always available in any mode.',
  'system.storage.fsSummary':
    'Used {used} / total {total}, {available} available; a total of 0 means the current platform does not support probing.',
  'system.storage.dirTitle': 'Directory details',
  'system.storage.dirDescriptionScanned':
    'Sorted by actual bytes in descending order; the log directory and an externally configured import inbox may live outside the storage root and are marked separately.',
  'system.storage.dirDescriptionFast':
    'In low IO mode "Usage" and "Files" come from database-registered values; real bytes require a deep scan.',
  'system.storage.colDirectory': 'Directory',
  'system.storage.colPath': 'Path',
  'system.storage.colUsage': 'Usage',
  'system.storage.colDbBytes': 'Registered bytes',
  'system.storage.colFileCount': 'Files',
  'system.storage.colDirCount': 'Subdirectories',
  'system.storage.colSkipped': 'Skipped',
  'system.storage.outsideRoot': 'Outside root',
  'system.storage.truncatedTag': 'Truncated',
  'system.storage.missing': 'Missing',
  'system.storage.registeredSuffix': ' (registered)',
  'system.storage.empty': 'No directory data yet, click Refresh to retry.'
};
