import brandIconUrl from '../assets/brand-icon.png';
import {
 ArrowLeft, ArrowLeftRight, ArrowRight, ArrowUp, ArrowUpRight, CornerDownRight, ListEnd, Bold, Check, ChevronDown, ChevronRight, ChevronsLeft, CircleArrowUp, CircleHelp, CodeXml, Copy, Scissors, ClipboardPaste,
 SquareCheckBig, Clock3, Link, Rss, Share2, Download, Ellipsis, FileText, Folder, FolderSync, FolderUp, Globe, History, Info, Italic, List, ListOrdered,
 Maximize, MessageSquareText, Minus, Moon, Network, PanelLeft, Pause, Play, Pencil, Plus, Quote, Image as ImageGlyph,
 Redo2, RefreshCw, Route, Search, SlidersHorizontal, Square, Strikethrough, Sun, Trash2, Undo2, X, Plug, CircleAlert,
 Eye, EyeOff, Computer, Disc, HardDrive, House, Monitor, Server, Usb, type LucideIconData, Compass, BookOpen, PanelsTopLeft, LockKeyhole, Star, Smile, Leaf, Coffee, Plane, Trophy, Lightbulb, Heart, LayoutGrid, ListFilter, ArrowUpDown,
} from '@lucide/icons';
import {buildLucideSvg} from '@lucide/icons/build';

const glyph:Record<string,LucideIconData>={
 folder:Folder,'folder-sync':FolderSync,eye:Eye,'eye-off':EyeOff,'folder-up':FolderUp,file:FileText,chat:MessageSquareText,search:Search,plus:Plus,
 chevron:ChevronRight,'chevrons-left':ChevronsLeft,down:ChevronDown,check:Check,globe:Globe,settings:SlidersHorizontal,
 sun:Sun,moon:Moon,arrow:ArrowUp,back:ArrowLeft,forward:ArrowRight,close:X,panel:PanelLeft,info:Info,
 edit:Pencil,queue:ListEnd,steer:CornerDownRight,download:Download,refresh:RefreshCw,update:CircleArrowUp,more:Ellipsis,bold:Bold,italic:Italic,
 strike:Strikethrough,filter:ListFilter,sort:ArrowUpDown,grid:LayoutGrid,bulletList:List,orderedList:ListOrdered,blockquote:Quote,
 codeBlock:CodeXml,undo:Undo2,redo:Redo2,stop:Square,minimize:Minus,maximize:Maximize,
 book:BookOpen,lock:LockKeyhole, star:Star, tasks:SquareCheckBig, clock:Clock3, rss:Rss, share:Share2, copy:Copy, delete:Trash2, pause:Pause, play:Play, history:History, link:Link, cut:Scissors, paste:ClipboardPaste,
 externalLink:ArrowUpRight,plug:Plug,network:Network,route:Route,switch:ArrowLeftRight,help:CircleHelp,alert:CircleAlert,
 compass:Compass,home:House,desktop:Monitor,drive:HardDrive,usb:Usb,server:Server,disc:Disc,computer:Computer,image:ImageGlyph,
};
export const icon=(name:string)=>buildLucideSvg(glyph[name],{
 className:'icon',hasA11yProp:false,attributes:{focusable:'false'},
});
export const logo=`<img class="brand-mark" src="${brandIconUrl}" alt="" aria-hidden="true" draggable="false">`;
