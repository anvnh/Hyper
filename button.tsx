import React from "react"
import {Slot} from "@radix-ui/react-slot"
import {cva} from "class-variance-authority"
import {twMerge} from "tailwind-merge"
const buttonVariants=cva("inline-flex items-center justify-center gap-2 rounded-lg px-4 h-10 font-medium focus-visible:ring-2 disabled:opacity-50",{variants:{variant:{default:"bg-teal-700 text-white hover:bg-teal-800",ghost:"hover:bg-slate-100",outline:"border bg-white hover:bg-slate-50"}},defaultVariants:{variant:"default"}})
export const Button=React.forwardRef<HTMLButtonElement,React.ButtonHTMLAttributes<HTMLButtonElement>&{variant?:"ghost"|"outline"|"default",asChild?:boolean}>(({variant,className,asChild,...props},ref)=>{
 const Comp=asChild?Slot:"button"
 return <Comp ref={ref} className={twMerge(buttonVariants({variant}),className)} {...props}/>
})