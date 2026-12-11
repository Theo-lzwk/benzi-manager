SELECT json_object(
 'format',1,'appVersion',?2,'writtenAt',?3,
 'editions',(SELECT json_group_array(json_object(
   'relPath',rel_path,'format',format,'sizeBytes',size_bytes,'mtimeNs',mtime_ns,
   'pageCount',page_count,'fp',CASE WHEN fp IS NOT NULL THEN lower(hex(fp)) END,
   'fpAlgo',fp_algo,'work',work_id)) FROM editions WHERE root_id=?1),
 'works',(SELECT json_group_array(json_object(
   'key',w.id,'title',w.title,'rating',w.rating,'ratingSource',w.rating_source,'acquiredAt',w.acquired_at,
   'tags',(SELECT json_group_array(json_object('namespace',t.namespace,'name',t.name,
     'source',a.source,'confirmed',json(CASE a.confirmed WHEN 1 THEN 'true' ELSE 'false' END)))
     FROM work_tags a JOIN tags t ON t.id=a.tag_id WHERE a.work_id=w.id AND (a.source='manual' OR a.confirmed=1)),
   'vetoes',(SELECT json_group_array(json_object('namespace',t.namespace,'name',t.name))
     FROM tag_vetoes a JOIN tags t ON t.id=a.tag_id WHERE a.work_id=w.id),
   'series',(SELECT json_group_array(json_object('name',s.name,'index',a.ordinal))
     FROM work_series a JOIN series s ON s.id=a.series_id WHERE a.work_id=w.id AND a.source='manual'),
   'progress',(SELECT json_group_array(json_object('relPath',e.rel_path,'page',p.page,'pageCount',p.page_count,'updatedAt',p.updated_at))
     FROM editions e JOIN progress p ON p.edition_id=e.id WHERE e.work_id=w.id AND e.root_id=?1),
   'sessions',(SELECT json_group_array(json_object('relPath',e.rel_path,'startedAt',s.started_at,'endedAt',s.ended_at,'pagesTurned',s.pages_turned))
     FROM editions e JOIN reading_sessions s ON s.edition_id=e.id WHERE e.work_id=w.id AND e.root_id=?1)
 )) FROM works w WHERE w.id IN (SELECT work_id FROM editions WHERE root_id=?1)),
 'folderRules',(SELECT json_group_array(json_object('relPath',rel_path,'meaning',meaning,
   'value',value,'source',source,'updatedAt',updated_at)) FROM folder_rules WHERE root_id=?1))

