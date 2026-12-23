(function(){
var top=window.parent;if(top===window)return;
var marks={text:'data-edit',link:'data-edit-link',image:'data-edit-image'};
function key(node,kind){var own=(node.getAttribute(marks[kind])||'').trim();return own||(kind==='text'?'':(node.getAttribute(marks.text)||'').trim())}
function nodes(kind,name){var found=document.querySelectorAll('['+marks[kind]+']'),out=[];for(var i=0;i<found.length;i++)if(key(found[i],kind)===name)out.push(found[i]);return out}
function put(node,kind,value){
if(kind==='link')return node.setAttribute('href',value);
if(kind==='image'){if(node.getAttribute('src')===value)return;node.removeAttribute('srcset');node.removeAttribute('sizes');return node.setAttribute('src',value)}
node.textContent='';value.split('\n').forEach(function(line,at){if(at)node.appendChild(document.createElement('br'));node.appendChild(document.createTextNode(line))})}
var samples=[],spare=document.createElement('style'),paint=document.createElement('style');
spare.textContent='[data-sn-off]{display:none!important}';document.head.appendChild(spare);document.head.appendChild(paint);
function each(list,call){Array.prototype.slice.call(list).forEach(call)}
function near(node){for(var up=node.parentElement;up;up=up.parentElement)if(up.hasAttribute('data-block')&&!/^(HTML|BODY|MAIN)$/.test(up.tagName))return up;return null}
function name(node){return(node.getAttribute('data-block')||'').trim()}
function off(node,yes){if(yes)node.setAttribute('data-sn-off','');else node.removeAttribute('data-sn-off')}
function sample(box){for(var i=0;i<samples.length;i++)if(samples[i].box===box)return samples[i].card;
var card=box.firstElementChild&&box.firstElementChild.cloneNode(true);samples.push({box:box,card:card});return card}
function deal(box,cards){var first=sample(box);if(!first)return;box.textContent='';cards.forEach(function(card){
var copy=first.cloneNode(true),parts=[].slice.call(copy.querySelectorAll('[data-tariff]'));if(copy.hasAttribute('data-tariff'))parts.unshift(copy);
parts.forEach(function(part){var what=(part.getAttribute('data-tariff')||'').trim();
if(card[what]===undefined)return part.parentNode&&part.parentNode.removeChild(part);
if(what==='link')part.setAttribute('href',card[what]);else put(part,'text',card[what])});
box.appendChild(copy);box.appendChild(document.createTextNode(' '))})}
function arrange(order){var groups=[];
each(document.querySelectorAll('[data-block]'),function(node){if(order.indexOf(name(node))<0||near(node))return;
var group=groups.filter(function(item){return item.parent===node.parentNode})[0];
if(!group)groups.push(group={parent:node.parentNode,nodes:[]});group.nodes.push(node)});
groups.forEach(function(group){var next=group.nodes.map(function(node,at){return{node:node,at:at}}).sort(function(a,b){return order.indexOf(name(a.node))-order.indexOf(name(b.node))||a.at-b.at});
if(next.every(function(item,at){return item.at===at}))return;
var marks=group.nodes.map(function(node){var mark=document.createComment('');group.parent.replaceChild(mark,node);return mark});
next.forEach(function(item,at){group.parent.replaceChild(item.node,marks[at])})})}
function look(state){arrange(state.order);
each(document.querySelectorAll('[data-block]'),function(node){off(node,state.hidden.indexOf(name(node))>=0&&!near(node))});
each(document.querySelectorAll('[data-tariffs]'),function(box){var block=box.closest('[data-block]'),id=(box.getAttribute('data-tariffs')||'').trim()||(block?name(block):'tariffs'),cards=state.cards[id];
if(!cards)return;deal(box,cards);off(box,!cards.length);
if(!cards.length&&block&&state.order.indexOf(name(block))>=0){var others=[].slice.call(block.querySelectorAll('[data-tariffs]'));if(others.every(function(one){return one===box||one.hasAttribute('data-sn-off')}))off(block,true)}});
each(document.querySelectorAll('img[data-logo]'),function(node){
if(node.snLogo===undefined)node.snLogo=[node.getAttribute('src'),node.getAttribute('srcset')];
if(state.logo){node.removeAttribute('srcset');if(node.getAttribute('src')!==state.logo)node.setAttribute('src',state.logo)}
else{if(node.snLogo[0]!==null)node.setAttribute('src',node.snLogo[0]);if(node.snLogo[1]!==null)node.setAttribute('srcset',node.snLogo[1])}});
paint.textContent=state.css}
window.addEventListener('message',function(event){
var data=event.data;if(event.source!==top||!data||data.type!=='sn-site-fields')return;
if(data.look)look(data.look);
(data.fields||[]).forEach(function(field){if(marks[field.kind])nodes(field.kind,field.key).forEach(function(node){put(node,field.kind,String(field.value))})});
if(data.focus){var found=data.focus.block?document.querySelector('[data-block="'+data.focus.block+'"]'):nodes(data.focus.kind,data.focus.key)[0];if(found)found.scrollIntoView({block:data.focus.block?'start':'center',behavior:'smooth'})}});
document.addEventListener('click',function(event){
var target=event.target,node=target.closest&&target.closest('[data-edit],[data-edit-link],[data-edit-image],[data-tariff],[data-logo]');if(!node)return;
event.preventDefault();if(node.hasAttribute('data-logo'))return top.postMessage({type:'sn-site-pick',id:'look'},'*');
if(!node.hasAttribute(marks.text)&&!node.hasAttribute(marks.link)&&!node.hasAttribute(marks.image)){var block=node.closest('[data-block]');return block&&top.postMessage({type:'sn-site-pick',id:'block:'+name(block)},'*')}var kind=node.hasAttribute(marks.text)?'text':node.hasAttribute(marks.image)?'image':'link';
top.postMessage({type:'sn-site-pick',id:kind+':'+key(node,kind)},'*')},true);
top.postMessage({type:'sn-site-ready'},'*')})()