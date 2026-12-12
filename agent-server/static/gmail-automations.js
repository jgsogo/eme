(() => {
  const $ = id => document.getElementById(id);
  const account = $('gmail-account'), status = $('gmail-automation-status');
  let filters = [];
  const request = async (url, options={}) => {
    const response = await fetch(url, {credentials:'same-origin', headers:{'Content-Type':'application/json', ...(options.headers||{})}, ...options});
    if (!response.ok) throw new Error((await response.text()) || response.statusText);
    return response.status === 204 ? null : response.json();
  };
  const setStatus = (message, error=false) => { status.textContent=message; status.classList.toggle('error',error); };
  const clearEditor = () => {
    $('gmail-filter-form').reset(); $('gmail-filter-id').value=''; $('gmail-filter-enabled').checked=true;
    $('gmail-filter-editor-title').textContent='Create filter';
  };
  const loadFilters = async () => {
    if (!account.value) return;
    const data=await request('/gmail/automations?connection_id='+encodeURIComponent(account.value));
    $('gmail-interval').value=Math.round((data.account?.interval_seconds || 900)/60);
    filters=data.filters || [];
    renderFilters();
  };
  const renderFilters = () => {
    const root=$('gmail-filter-list'); root.replaceChildren();
    $('gmail-filter-count').textContent=filters.length ? String(filters.length) : '';
    if (!filters.length) { const p=document.createElement('p'); p.className='empty'; p.textContent='No filters yet. Create one to get started.'; root.append(p); return; }
    for (const f of filters) {
      const item=document.createElement('article'); item.className='gmail-filter-item';
      const heading=document.createElement('div'); heading.className='gmail-filter-item-heading';
      const title=document.createElement('strong'); title.textContent=f.name; heading.append(title);
      const state=document.createElement('span'); state.className='gmail-filter-state'+(f.enabled?' enabled':''); state.textContent=f.enabled?'Enabled':'Disabled'; heading.append(state); item.append(heading);
      const query=document.createElement('p'); query.className='hint'; query.textContent=f.query || 'Matches every new email'; item.append(query);
      const agent=document.createElement('p'); agent.className='gmail-filter-agent'; agent.textContent=f.agent; item.append(agent);
      const actions=document.createElement('div'); actions.className='gmail-filter-actions';
      const edit=document.createElement('button'); edit.type='button'; edit.className='secondary'; edit.textContent='Edit';
      edit.addEventListener('click',()=>{ $('gmail-filter-id').value=f.id; $('gmail-filter-name').value=f.name; $('gmail-filter-query').value=f.query; $('gmail-filter-agent').value=f.agent; $('gmail-filter-prompt').value=f.prompt; $('gmail-filter-enabled').checked=f.enabled; $('gmail-filter-editor-title').textContent='Edit filter'; $('gmail-filter-name').focus(); });
      const remove=document.createElement('button'); remove.type='button'; remove.className='danger'; remove.textContent='Delete';
      remove.addEventListener('click',async()=>{if(!confirm('Delete this filter?'))return;try{await request('/gmail/automations/filters/'+f.id+'?connection_id='+encodeURIComponent(account.value),{method:'DELETE'});await loadFilters();setStatus('Filter deleted.');}catch(e){setStatus(e.message,true);}});
      actions.append(edit,remove); item.append(actions); root.append(item);
    }
  };
  const load = async () => {
    try {
      const [connections,agents]=await Promise.all([request('/integrations/google/connections'),request('/agents')]);
      const usable=(connections||[]).filter(c=>c.gmail_access && c.status==='active');
      account.replaceChildren();
      for(const c of usable){const option=document.createElement('option');option.value=c.id;option.textContent=(c.email||'Google account')+' · '+c.gmail_access;account.append(option);}
      if(!usable.length){account.add(new Option('Connect a Gmail account first',''));setStatus('No Gmail-enabled Google account is connected.',true);return;}
      const emailAgents=agents.filter(a=>a.tools && a.tools.includes('google.email.get'));
      $('gmail-filter-agent').replaceChildren(...emailAgents.map(a=>new Option(a.name+' — '+a.description,a.name)));
      if(!emailAgents.length) throw new Error('No configured agent currently has the google.email.get tool enabled.');
      await loadFilters();
    } catch(e) { setStatus(e.message,true); }
  };
  account.addEventListener('change',()=>loadFilters().catch(e=>setStatus(e.message,true)));
  $('save-gmail-interval').addEventListener('click',async()=>{
    const minutes=Number($('gmail-interval').value);
    if(!Number.isInteger(minutes)||minutes<5||minutes>1440){setStatus('Choose an interval between 5 and 1440 minutes.',true);return;}
    try{await request('/gmail/automations/settings',{method:'POST',body:JSON.stringify({connection_id:account.value,interval_seconds:minutes*60})});setStatus('Polling interval saved.');}
    catch(e){setStatus(e.message,true);}
  });
  $('gmail-filter-form').addEventListener('submit',async event=>{
    event.preventDefault();
    const body={id:$('gmail-filter-id').value||null,connection_id:account.value,name:$('gmail-filter-name').value,query:$('gmail-filter-query').value,agent:$('gmail-filter-agent').value,prompt:$('gmail-filter-prompt').value,enabled:$('gmail-filter-enabled').checked};
    try{await request('/gmail/automations/filters',{method:'POST',body:JSON.stringify(body)});clearEditor();await loadFilters();setStatus('Filter saved.');}
    catch(e){setStatus(e.message,true);}
  });
  $('cancel-gmail-filter').addEventListener('click',clearEditor);
  load();
})();