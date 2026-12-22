(function(){
var top=window.parent;if(top===window)return;
var marks={text:'data-edit',link:'data-edit-link',image:'data-edit-image'};
function key(node,kind){var own=(node.getAttribute(marks[kind])||'').trim();return own||(kind==='text'?'':(node.getAttribute(marks.text)||'').trim())}
function nodes(kind,name){var found=document.querySelectorAll('['+marks[kind]+']'),out=[];for(var i=0;i<found.length;i++)if(key(found[i],kind)===name)out.push(found[i]);return out}
function put(node,kind,value){
if(kind==='link')return node.setAttribute('href',value);
if(kind==='image'){if(node.getAttribute('src')===value)return;node.removeAttribute('srcset');node.removeAttribute('sizes');return node.setAttribute('src',value)}
node.textContent='';value.split('\n').forEach(function(line,at){if(at)node.appendChild(document.createElement('br'));node.appendChild(document.createTextNode(line))})}
window.addEventListener('message',function(event){
var data=event.data;if(event.source!==top||!data||data.type!=='sn-site-fields')return;
(data.fields||[]).forEach(function(field){if(marks[field.kind])nodes(field.kind,field.key).forEach(function(node){put(node,field.kind,String(field.value))})});
if(data.focus){var found=nodes(data.focus.kind,data.focus.key)[0];if(found)found.scrollIntoView({block:'center',behavior:'smooth'})}});
document.addEventListener('click',function(event){
var node=event.target.closest&&event.target.closest('[data-edit],[data-edit-link],[data-edit-image]');if(!node)return;
event.preventDefault();var kind=node.hasAttribute(marks.text)?'text':node.hasAttribute(marks.image)?'image':'link';
top.postMessage({type:'sn-site-pick',id:kind+':'+key(node,kind)},'*')},true);
top.postMessage({type:'sn-site-ready'},'*')})()