import { foldText, locale, t } from "@volt/web-foundation";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { RecordingList, useDvr, type Recording } from "./guide-recordings";
import { RemindButton } from "./guide-reminders";
import { LiveTvPlayer, type LiveChannel, type LiveProgram, type LiveTvGuide } from "./live-tv";
import type { VoltRuntimeLike } from "./runtime/module";
import { isTelevision, isTelevisionBackKey } from "./device";
import "./live-guide.css";

const halfHour = 1_800_000;
/** Channel keys on remotes; Page keys stand in on keyboards. Up is the next channel. */
export function channelStep(key: string): 1 | -1 | 0 {
  return key === "ChannelUp" || key === "PageUp" ? 1 : key === "ChannelDown" || key === "PageDown" ? -1 : 0;
}
const span = 6 * halfHour;
const time = (ms: number) => new Date(ms).toLocaleTimeString(locale(), {hour:"2-digit", minute:"2-digit", hourCycle:"h23"});
const date = (day: Date) => day.toLocaleDateString(locale(), {weekday:"short", day:"numeric", month:"short"});
const sourceList: NonNullable<LiveTvGuide["kodiSources"]> = [];
type KodiSnapshot = {channels: LiveChannel[]; error?: string};

function useKodiGuide(runtime: VoltRuntimeLike, sources: typeof sourceList, refresh: number) {
  const [snapshots,setSnapshots] = useState<Record<string,KodiSnapshot>>({});
  useEffect(() => {
    let active = true;
    const stops = sources.map(source => {
      let timer: ReturnType<typeof setTimeout>;
      let busy = false;
      async function load() {
        clearTimeout(timer);
        if (!active || busy || document.hidden) return;
        busy = true;
        try {
          if (!runtime.kodiMenu) throw Error(t("Update this player to load live channels."));
          const { kodiMenu } = await runtime.kodiMenu(source.id,"live");
          if (active) setSnapshots(values => ({...values,[source.id]:{channels:kodiMenu.filter(entry => !entry.folder).map(entry => ({
            id:`kodi:${source.id}:${entry.id}`, name:entry.name, number:"", group:"", sourceName:source.name, programs:[],
          }))}}));
        } catch {
          if (active) setSnapshots(values=>({...values,[source.id]:{channels:values[source.id]?.channels ?? [],error:t("{source}: live channels could not refresh. Retrying…", { source: source.name })}}));
        } finally {
          busy=false;
          if(active) timer=setTimeout(load,5000);
        }
      }
      void load();
      document.addEventListener("visibilitychange",load);
      return () => { clearTimeout(timer);document.removeEventListener("visibilitychange",load); };
    });
    return () => {active=false;stops.forEach(stop=>stop());};
  },[runtime,sources,refresh]);
  return snapshots;
}

const currentProgram=(channel:LiveChannel,now:number) => channel.programs.find(p=>p.startsAt<=now && p.endsAt>now);
function monogram(name: string) {
  const words = name.trim().split(/\s+/);
  return (words.length < 2 ? words[0]?.slice(0,2) : words.slice(0,2).map(word=>word[0]).join("")).toUpperCase();
}
function channelColor(id:string) {
  let n=0;for(const c of id)n=(31*n+c.charCodeAt(0))>>>0;
  return ["#5fd3d0","#ada0e4","#e6b360","#90bdc7","#a88bc4","#dda691","#9aadc6"][n%7];
}

export function LiveGuide({runtime,guide,refresh,onRefresh,channelId,onChannelOpened,onPlaying}:{
  runtime:VoltRuntimeLike;guide:LiveTvGuide;refresh:number;onRefresh:()=>void;channelId?:string|null;onChannelOpened?:()=>void;onPlaying?:()=>void;
}) {
  const television = isTelevision(navigator.userAgent);
  const profile=runtime.authSnapshot?.()?.viewer?.profile.id;
  const sources=guide.kodiSources ?? sourceList;
  const snapshots=useKodiGuide(runtime,sources,refresh);
  const channels=useMemo(()=>[...guide.channels,...sources.flatMap(s=>snapshots[s.id]?.channels ?? [])],[guide.channels,sources,snapshots]);
  const [now,setNow]=useState(Date.now);
  const [day,setDay]=useState(0);
  const [offset,setOffset]=useState(0);
  const [filter,setFilter]=useState("");
  const [group,setGroup]=useState("");
  const [showFilters,setShowFilters]=useState(false);
  const [favoritesOnly,setFavoritesOnly]=useState(false);
  const [recordings,setRecordings]=useState(false);
  const [limit,setLimit]=useState(80);
  const [choice,setChoice]=useState<{id:string;start?:number} | null>(null);
  const [watchingChannel,setWatchingChannel]=useState<LiveChannel | null>(null);
  const watching = channels.find(channel => channel.id === watchingChannel?.id) ?? watchingChannel;
  const watchButton=useRef<HTMLButtonElement>(null);
  const filtersButton=useRef<HTMLButtonElement>(null);
  const recordingsButton=useRef<HTMLButtonElement>(null);
  const playOrigin=useRef<HTMLButtonElement>(null);
  const key="volt.live.favourites/"+(profile ?? "local");
  const [favorites,setFavorites]=useState<string[]>(()=>{
    try {const items=JSON.parse(localStorage.getItem(key) ?? "[]");return Array.isArray(items)?items.filter(x=>typeof x==="string"):[];}catch{return [];}
  });
  useEffect(()=>{const timer=setInterval(()=>setNow(Date.now()),30_000);return ()=>clearInterval(timer);},[]);
  useEffect(()=>{if(!channelId)return;const channel=channels.find(c=>c.id===channelId);if(channel){playOrigin.current=null;setWatchingChannel(channel);setChoice({id:channel.id});onChannelOpened?.();}},[channelId,channels,onChannelOpened]);
  const dvr=useDvr(runtime,!!guide.dvrSupported,profile);
  const scheduled=dvr.items.filter(r=>r.status==="scheduled" || r.status==="recording");
  const dayDate=new Date(now);
  dayDate.setDate(dayDate.getDate()+day);
  const beginning=new Date(dayDate);beginning.setHours(0,0,0,0);
  const ceiling=new Date(beginning);ceiling.setDate(ceiling.getDate()+1);
  const base=Math.min(ceiling.getTime()-span,Math.floor(dayDate.getTime()/(2*halfHour))*2*halfHour);
  const start=Math.max(beginning.getTime(),Math.min(ceiling.getTime()-span,base+offset*span));
  const end=start+span;
  function selectDay(value:number) {setDay(value);setOffset(0);setChoice(null);setWatchingChannel(null);setRecordings(false);}
  const query=foldText(filter.trim());
  const visible=channels.filter(c=>(!favoritesOnly || favorites.includes(c.id)) && (!group || (c.group || c.sourceName)===group) &&
    (!query || foldText([c.name,c.number,c.group,c.sourceName].join(" ")).includes(query)));
  const featured=visible.find(c=>c.id===choice?.id) ?? visible.find(c=>c.programs.some(p=>p.startsAt<end && p.endsAt>start)) ?? visible[0];
  const program=featured && (choice?.id===featured.id && choice.start!==undefined ? featured.programs.find(p=>p.startsAt===choice.start) : undefined)
    || (featured && day===0 && offset===0 ? currentProgram(featured,now) : undefined)
    || featured?.programs.find(p=>p.startsAt<end && p.endsAt>start);
  const selectedRecording=program && scheduled.find(r=>r.channelId===featured?.id && r.startsAt===program.startsAt);
  const airing=!!program && program.startsAt<=now && program.endsAt>now;
  function select(channel:LiveChannel,program?:LiveProgram) {
    setChoice({id:channel.id,start:program?.startsAt});setWatchingChannel(null);
  }
  function play(channel:LiveChannel, origin:HTMLButtonElement) {
    playOrigin.current=origin;
    setChoice({id:channel.id});
    setWatchingChannel(channel);
  }
  function playRecording(recording:Recording, origin:HTMLButtonElement) {
    playOrigin.current=origin;
    setWatchingChannel({id:`recording:${recording.id}`,name:recording.title,number:"",group:"",sourceName:recording.channelName,programs:[]});
  }
  const restoreGuideFocus = useRef(false);
  useLayoutEffect(() => {
    if (television && !watching && restoreGuideFocus.current) {
      restoreGuideFocus.current = false;
      const origin = playOrigin.current;
      (origin?.isConnected ? origin : watchButton.current)?.focus({ preventScroll: true });
    }
  }, [television, watching]);
  function closePreview() {
    restoreGuideFocus.current = true;
    setWatchingChannel(null);
  }
  const channelList = visible.some(channel => channel.id === watching?.id) ? visible : channels;
  function stepChannel(direction: -1 | 1) {
    setWatchingChannel(current => {
      const index = channelList.findIndex(channel => channel.id === current?.id);
      if (index < 0) return direction === 1 ? channelList[0] : channelList[channelList.length - 1];
      return channelList[(index + direction + channelList.length) % channelList.length];
    });
  }
  const playingRecording = !!watching?.id.startsWith("recording:");
  const player = watching && <LiveTvPlayer key={watching.id} runtime={runtime} channel={watching} recording={playingRecording}
    current={currentProgram(watching, now)}
    upcoming={watching.programs.reduce<LiveProgram | undefined>((next, entry) =>
      entry.startsAt > now && (!next || entry.startsAt < next.startsAt) ? entry : next, undefined)}
    onClose={closePreview} onUnavailable={playingRecording ? undefined : onRefresh} onPlaying={onPlaying}
    onStepChannel={!playingRecording && channelList.length > 1 ? stepChannel : undefined} />;
  function favorite(channel:LiveChannel) {
    const next=favorites.includes(channel.id)?favorites.filter(id=>id!==channel.id):[...favorites,channel.id];
    setFavorites(next);try {localStorage.setItem(key,JSON.stringify(next));}catch{/* This session retains the change. */}
  }
  const groups=[...new Set(channels.map(c=>c.group || c.sourceName).filter(Boolean))].sort();
  const badge=(c:LiveChannel)=><span className="epg-monogram" style={{backgroundColor:channelColor(c.id)}}>{monogram(c.name)}</span>;
  return <>
    <div className="epg-guide-content" inert={television && !!watching} onKeyDown={event => {
      if (!television || !isTelevisionBackKey(event) || !(recordings || showFilters)) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat) return;
      if (recordings) {
        setRecordings(false);
        if (playingRecording) setWatchingChannel(null);
        recordingsButton.current?.focus({ preventScroll: true });
      } else {
        setShowFilters(false);
        filtersButton.current?.focus({ preventScroll: true });
      }
    }}>
    {featured && <section className="epg-feature" aria-label={t("Programme details")}>
      <div className="epg-preview">{television ? <div className="epg-preview-art epg-preview-poster" aria-hidden="true">
          <span className="epg-live-tag">● {airing || !program ? t("LIVE NOW") : t("LIVE TV")}</span></div> : !playingRecording && player ||
        <button type="button" className="epg-preview-art" onClick={event=>play(featured,event.currentTarget)} aria-label={t("Play preview of {channel}", { channel: featured.name })}>
          <span className="epg-live-tag">● {airing || !program ? t("LIVE NOW") : t("LIVE TV")}</span>
          <span className="epg-preview-label">{`▷ ${t("LIVE PREVIEW")}`}</span></button>}</div>
      <div className="epg-feature-info"><span className="epg-kicker">{[featured.number,featured.name].filter(Boolean).join(" ")}{program && ` · ${time(program.startsAt)}–${time(program.endsAt)}`}</span>
        <h2>{program?.title ?? featured.name}</h2>
        <div className="epg-meta">{program ? [program.category,t("{minutes} min", { minutes: Math.round((program.endsAt-program.startsAt)/60000) })].filter(Boolean).join(" · ") : t("Live channel")}
          {program?.isNew && <span>{t("NEW")}</span>}</div>
        {(program?.description || !program) && <p>{program?.description || t("Programme listings are unavailable for this channel.")}</p>}
        <div className="epg-actions"><button ref={watchButton} className="primary-button" aria-label={t("Watch {channel} live", { channel: featured.name })} onClick={event=>play(featured,event.currentTarget)}>{`▶　${t("Watch live")}`}</button>
          {profile && guide.dvrSupported && program && program.endsAt>now && !featured.id.startsWith("kodi:") &&
            <button className="secondary-button" disabled={dvr.pending || !!selectedRecording} onClick={()=>void dvr.record(featured,program)}><span className="epg-record-dot">○</span> {selectedRecording ? selectedRecording.status==="recording"?t("Recording now"):t("Recording scheduled") : t("Record")}</button>}
          {profile && program && <RemindButton profile={profile} channel={featured} program={program}/>}
          <button className="epg-favorite" aria-label={favorites.includes(featured.id)?t("Remove channel from favourites"):t("Add channel to favourites")} aria-pressed={favorites.includes(featured.id)} onClick={()=>favorite(featured)}>☆</button>
        </div>{dvr.error && <p role="alert">{dvr.error}</p>}
      </div>
    </section>}
    <div className="epg-toolbar"><div><h2>{t("Guide")}</h2>{[0,1,2].map(value=>{const d=new Date(now);d.setDate(d.getDate()+value);
      return <button key={value} aria-pressed={!recordings && day===value} onClick={()=>selectDay(value)}>{value===0?t("Today"):value===1?t("Tomorrow"):date(d)}</button>;})}</div>
      <div><button ref={filtersButton} aria-expanded={showFilters} onClick={()=>setShowFilters(!showFilters)}>{group || t("All channels")} ⌄</button>
        <button aria-pressed={favoritesOnly} onClick={()=>{setFavoritesOnly(!favoritesOnly);setLimit(80);setWatchingChannel(null);}}>{t("Favourites")}</button>
        {guide.dvrSupported && profile && <button ref={recordingsButton} aria-pressed={recordings} onClick={()=>{setRecordings(!recordings);if(playingRecording)setWatchingChannel(null);}}>{scheduled.length>0 ? t("Recordings · {count} scheduled", { count: scheduled.length }) : t("Recordings")}</button>}
      </div></div>
    {showFilters && <div className="epg-filters"><label>{t("Find a channel")} <input type="search" placeholder={t("Channel name or number")} value={filter} onChange={e=>{setFilter(e.target.value);setLimit(80);setWatchingChannel(null);}}/></label>
      {groups.length>0 && <label>{t("Channel group")} <select value={group} onChange={e=>{setGroup(e.target.value);setLimit(80);setWatchingChannel(null);}}><option value="">{t("All channels")}</option>{groups.map(g=><option key={g}>{g}</option>)}</select></label>}
      <button onClick={onRefresh}>{t("Refresh guide")}</button>
      {guide.provider && <a href={guide.provider.url} target="_blank" rel="noopener noreferrer">{guide.provider.name} ↗</a>}
    </div>}
    {sources.map(s=>snapshots[s.id]?.error && <p key={s.id} role="status">{snapshots[s.id].error}</p>)}
    {recordings ? <>{playingRecording && !television && <div className="epg-recording-player">{player}</div>}
      <RecordingList dvr={dvr} onPlay={playRecording}/></> : visible.length ? <>
      <div className="epg-scroll"><div className="epg-table" role="list" aria-label={t("TV guide")}>
        <div className="epg-times"><div className="epg-date"><button aria-label={t("Earlier programmes")} disabled={start===beginning.getTime()} onClick={()=>{setOffset(offset-1);setChoice(null);}}>‹</button>{date(beginning)}<button aria-label={t("Later programmes")} disabled={end>=ceiling.getTime()} onClick={()=>{setOffset(offset+1);setChoice(null);}}>›</button></div>
          <div className="epg-hours">{Array.from({length:6},(_,i)=><time key={i}>{time(start+i*halfHour)}</time>)}</div></div>
        {start<=now && end>now && <div className="epg-clockline" aria-hidden="true"><i style={{left:`${100*(now-start)/span}%`}}><b>{time(now)}</b></i></div>}
        {visible.slice(0,limit).map(channel=>{
          const programs=channel.programs.filter(p=>p.startsAt<end && p.endsAt>start && p.endsAt>p.startsAt);
          return <article key={channel.id} className="epg-row" role="listitem">
            <button className="epg-station" onClick={event=>play(channel,event.currentTarget)} aria-label={t("Watch {channel}", { channel: channel.name })}>
              <small>{channel.number}</small>{badge(channel)}<strong>{channel.name}</strong></button>
            <div className="epg-slots">{programs.length ? programs.map(p=>{
              const from=Math.max(start,p.startsAt),until=Math.min(end,p.endsAt);
              const active=p.startsAt<=now && p.endsAt>now,record=scheduled.some(r=>r.channelId===channel.id && r.startsAt===p.startsAt);
              return <button key={p.startsAt+":"+p.title} aria-label={`${p.title}, ${time(p.startsAt)}–${time(p.endsAt)}`} aria-pressed={featured?.id===channel.id && program?.startsAt===p.startsAt}
                className="epg-cell" style={{left:`${100*(from-start)/span}%`,width:`calc(${100*(until-from)/span}% - 2px)`}}
                onClick={event => television && active ? play(channel, event.currentTarget) : select(channel,p)}>
                <strong>{record && <span aria-label={t("Recording")} className="epg-record-dot">● </span>}{p.title}</strong><small>{time(p.startsAt)}–{time(p.endsAt)}</small>
                {active && <i style={{width:`${100*(now-p.startsAt)/(p.endsAt-p.startsAt)}%`}}/>}</button>;
            }) : <button className="epg-cell epg-unlisted" aria-pressed={featured?.id===channel.id && !program} aria-label={t("Channel details for {channel}", { channel: channel.name })} onClick={()=>select(channel)}>
              <strong>{t("Programme listings unavailable")}</strong><small>{channel.sourceName}</small></button>}</div>
          </article>;
        })}
      </div></div>
      {visible.length>limit && <button className="secondary-button" onClick={()=>setLimit(n=>n+80)}>{t("Show more channels ({shown} of {total})", { shown: limit, total: visible.length })}</button>}
    </> : <div className="empty-note">{channels.length ? favoritesOnly?t("No matching favourites. Choose a channel and use the star to save it."):t("No matching channels.") :
      sources.length ? sources.some(s=>!snapshots[s.id])?t("Loading live channels…"):t("No live channels available yet. This list updates automatically.") :
      t("Add your first tuner or publish live channels in server settings.")}</div>}
    </div>
    {television && player && createPortal(player, document.body)}
  </>;
}
