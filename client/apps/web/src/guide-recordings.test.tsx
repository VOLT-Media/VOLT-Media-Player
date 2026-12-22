import {cleanup,fireEvent,render,screen,waitFor} from "@testing-library/react";
import {afterEach,expect,it,vi} from "vitest";
import {RecordingList,useDvr} from "./guide-recordings";
import type {VoltRuntimeLike} from "./runtime/module";
const record={id:"recording",channelId:"ch",channelName:"Channel",title:"Evening news",startsAt:1800000000000,endsAt:1800003000000,status:"scheduled"};
const runtime={authSnapshot:()=>({access_token:"test"})} as unknown as VoltRuntimeLike;
const onPlay=vi.fn();
function Harness(){const dvr=useDvr(runtime,true,"viewer");return <><button onClick={()=>void dvr.record({id:"ch",name:"Channel",number:"1",sourceName:"test",programs:[],group:""},{title:"Evening news",description:"",startsAt:record.startsAt,endsAt:record.endsAt})}>Record programme</button><RecordingList dvr={dvr} onPlay={onPlay}/></>}
afterEach(()=>{cleanup();vi.unstubAllGlobals();});
it("schedules using the exact server EPG timestamp, reloads state and confirms cancellation",async()=>{
  let items:typeof record[]=[];
  const fetch=vi.fn(async (_url:unknown,init:RequestInit)=>{
    const req=JSON.parse(String(init.body));let data;
    if(req.query.includes("ScheduleGuideRecording")) {expect(req.variables).toEqual({channelId:"ch",startsAt:String(record.startsAt)});items=[record];data={scheduleLiveTvRecording:record};}
    else if(req.query.includes("CancelGuideRecording")) {expect(req.variables).toEqual({id:record.id});items=[{...record,status:"cancelled"}];data={cancelLiveTvRecording:items[0]};}
    else data={liveTvRecordings:items};
    return new Response(JSON.stringify({data}));
  });vi.stubGlobal("fetch",fetch);
  render(<Harness/>);await waitFor(()=>expect(fetch).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByRole("button",{name:"Record programme"}));await screen.findByText("Scheduled");
  expect(screen.queryByRole("button",{name:/^Play/})).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:"Cancel recording of Evening news"}));expect(screen.getByText("Scheduled")).toBeVisible();
  fireEvent.click(screen.getByRole("button",{name:"Confirm cancellation"}));await screen.findByText("Cancelled");
});
it("plays a finished recording, and deletes it only after confirmation",async()=>{
  let items=[{...record,status:"completed"}];
  vi.stubGlobal("fetch",vi.fn(async (_url:unknown,init:RequestInit)=>{
    const req=JSON.parse(String(init.body));
    if(req.query.includes("DeleteGuideRecording")){expect(req.variables).toEqual({id:record.id});items=[];return new Response(JSON.stringify({data:{deleteLiveTvRecording:true}}));}
    return new Response(JSON.stringify({data:{liveTvRecordings:items}}));
  }));
  render(<Harness/>);
  fireEvent.click(await screen.findByRole("button",{name:"Play recording of Evening news"}));
  expect(onPlay).toHaveBeenCalledWith(items[0],expect.any(HTMLButtonElement));
  fireEvent.click(screen.getByRole("button",{name:"Delete recording of Evening news"}));
  expect(items).toHaveLength(1);
  fireEvent.click(screen.getByRole("button",{name:"Delete for good"}));
  await screen.findByText(/Select a programme in the guide/);
});
