import {cleanup,fireEvent,render,screen,waitFor} from "@testing-library/react";
import {afterEach,expect,it,vi} from "vitest";
import {RecordingList,useDvr} from "./guide-recordings";
import type {VoltRuntimeLike} from "./runtime/module";
const record={id:"recording",channelId:"ch",channelName:"Channel",title:"Evening news",startsAt:1800000000000,endsAt:1800003000000,status:"scheduled"};
const runtime={authSnapshot:()=>({access_token:"test"})} as unknown as VoltRuntimeLike;
function Harness(){const dvr=useDvr(runtime,true,"viewer");return <><button onClick={()=>void dvr.record({id:"ch",name:"Channel",number:"1",sourceName:"test",programs:[],group:""},{title:"Evening news",description:"",startsAt:record.startsAt,endsAt:record.endsAt})}>Record programme</button><RecordingList dvr={dvr}/></>}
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
  fireEvent.click(screen.getByRole("button",{name:"Record programme"}));await screen.findByText("scheduled");
  fireEvent.click(screen.getByRole("button",{name:"Cancel recording"}));expect(screen.getByText("scheduled")).toBeVisible();
  fireEvent.click(screen.getByRole("button",{name:"Confirm cancellation"}));await screen.findByText("cancelled");
});
