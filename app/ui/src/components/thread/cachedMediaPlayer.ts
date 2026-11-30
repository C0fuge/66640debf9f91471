type Player=HTMLImageElement|HTMLMediaElement;

// React may detach and reattach the same host ref without updating its props
// (StrictMode also does this for newly mounted players). Cleanup and setup must
// therefore be symmetric, without reopening or retaining a revoked resource.
export function cachedMediaPlayer(source:()=>string|null){
  let player:Player|null=null;
  function clear(){
    if(!player)return;
    if("pause" in player)player.pause();
    player.removeAttribute("src");
    if("load" in player)player.load();
  }
  function retain(element:Player|null){
    if(element===null){clear();player=null;return;}
    player=element;
    const current=source();
    if(current===null){clear();return;}
    if(element.getAttribute("src")!==current){
      element.setAttribute("src",current);
      if("load" in element)element.load();
    }
  }
  return {clear,retain};
}
